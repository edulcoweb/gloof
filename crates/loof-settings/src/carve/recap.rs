//! The recap sheet: the one Save of gloof, reviewed before it goes out.
//!
//! Every pending change is a sentence with its scope, grouped under the object it is about (a Dock,
//! a Battery, the whole desktop), never under a document name. Each one is a checkbox, checked by
//! default. `Save` sends the checked changes; the others stay in their drafts, and the sheet says how
//! many were left out. While the sheet is open the desktop shows what it would save: unchecking a
//! change takes it off the preview, checking it puts it back; closed, every draft is
//! previewed again.
//!
//! ```text
//! Review before saving                       [x]
//! 5 changes · 1 restarts the shell      2 left out
//! Dock main
//!  [x] Thickness 110 → 96 px                  Only this Dock
//!  [ ] Added Network to the Center zone       Dock main
//! Whole desktop
//!  [x] Added Dock "dock-2" on the bottom edge ↻ Whole desktop
//!  [x] Look: 2 values changed                 Whole desktop
//!      Palette · Primary: ■ #b853ca → ■ #e8584f
//!      Icons · Icon pack: gloof → Phosphor
//! ↻ Saving restarts the shell.            [Discard] [Save]
//! ```
//!
//! A sentence that sums several values up lists them under it, one line each, a colour shown by
//! its swatch beside its value. Each value is a change of its own in the model; the box of
//! the line checks or unchecks them all, and shows a dash when only some are checked.
//!
//! One list, the one of `All settings › Your changes` with boxes:
//!
//! ```text
//! dock-right's own look
//!  [-] Own look started   2 of 5 values  v          <- a parent: its count, its chevron
//!      | [x] Background › Material        [ Acrylic → Mica ]
//!      | [ ] Frame › Border › Top         [ 0 px → 2 px ]     <- the path tells two `Top` apart
//!      | [x] Frame › Padding › Top        [ 4 px → 8 px ]
//! ```
//!
//! The text of a line checks or unchecks it with its children, and only them. The value is a button:
//! it opens the pane (what the value applies to, what it was, `Why this value`) and checks nothing.
//! The pane stands at the right of the list in the full window and under it in the column. Beyond
//! four values a parent opens folded; its chevron is always there.
//!
//! One sheet ([`Shell::render_recap_sheet`]) serves both modes: a veil over the window and the panel
//! on top of the foot (`footer`), never over it, as high as its changes need and no higher than the
//! window. In Carve it takes the width of the column, in Settings 520 px at most, against the right.
//! The field `changes_open` of the [`Shell`] is "the recap is open" in both.
//!
//! The model does the arithmetic ([`loof_settings_model::recap`]): which changes exist, which
//! require which, and the partial save that sends the checked ones. This module draws it and relays
//! the gestures. Leaving Carve with drafts opens the sheet too ([`Shell::leave_carve`]): the sheet
//! is then "leaving", `Discard` leaves, and so does a save that clears the drafts.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::checkbox::{Checkbox, Checked};
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::tokens::{Tokens, parse_hex};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::cost::Cost;
use loof_settings_model::recap::{Cluster, GroupState, Kept, Recap, RecapDetail, RecapId, Row};

use crate::app::Shell;
use crate::chrome::{changes_text, kit_cost};
use crate::frame::Mode;

/// The widest the sheet gets. In Carve the column is not wider; in Settings the sheet leans on the
/// right edge of the window.
const SHEET_MAX_WIDTH: f32 = 520.;
/// The space between the sheet and the right edge of the window (the prototype's `right: 12px`).
const RIGHT_GUTTER: f32 = 12.;
/// The pane of a value, at the right of the list in the full window.
const PANE_WIDTH: f32 = 300.;
/// What the pane says while nothing is selected.
const PANE_EMPTY: &str = "Select a value to see where it comes from, and what it applies to.";

/// What the recap sheet remembers while it is open.
pub struct RecapUi {
    /// The changes left checked; at the opening, all of them.
    pub kept: Kept,
    /// The scrolling of the list of changes.
    pub scroll: ScrollHandle,
    /// Why the last Save did not go through (blockers, a refusal of the core), stated in the sheet.
    pub error: Option<SharedString>,
    /// The sheet was opened by leaving Carve: `Discard` leaves, and so does a save that leaves no
    /// draft.
    pub leaving: bool,
    /// Carve's root must take the keyboard on the next frame, so that Esc closes the sheet.
    pub focus_pending: bool,
    /// The sheet is the Keep of a Setup that is being tried on: its name. The sheet is titled
    /// `Keep <name>`, `Go back` takes the place of `Discard`, and what is left unchecked goes back
    /// as it was once the rest is saved.
    pub keeping: Option<String>,
    /// The clusters whose chevron was pressed, by group and label: one of more than
    /// four values is then unfolded, a smaller one folded.
    pub unfolded: std::collections::BTreeSet<(String, String)>,
    /// The change whose value was pressed: the pane tells where it comes from.
    pub selected: Option<RecapId>,
    /// ... and, for a change told as several lines (the settings of an Effect), which line.
    pub selected_line: Option<usize>,
    /// The changes left unchecked when the sheet was last closed without a Save: it opens again
    /// with them unchecked, so that going to a setting and back loses nothing (owner's review of
    /// 26 Nov). A Save or a Discard forgets them.
    pub left_out: std::collections::BTreeSet<RecapId>,
}

impl Default for RecapUi {
    fn default() -> Self {
        Self {
            kept: Kept::none(),
            scroll: ScrollHandle::new(),
            error: None,
            leaving: false,
            focus_pending: false,
            keeping: None,
            unfolded: Default::default(),
            selected: None,
            selected_line: None,
            left_out: Default::default(),
        }
    }
}

/// "3 changes · 1 restarts the shell": what the Save would send. `kept`: the checked changes,
/// `restarts`: how many of them restart the shell.
pub fn summary(kept: usize, restarts: usize) -> String {
    if kept == 0 {
        return "Nothing checked".to_owned();
    }
    match restarts {
        0 => changes_text(kept),
        1 => format!("{} · 1 restarts the shell", changes_text(kept)),
        count => format!("{} · {count} restart the shell", changes_text(kept)),
    }
}

impl Shell {
    // -----------------------------------------------------------------------------------------
    // Gestures
    // -----------------------------------------------------------------------------------------

    /// Opens the sheet on the pending changes, all checked. Nothing pending, nothing opens.
    pub(crate) fn open_recap(&mut self, cx: &mut Context<Self>) {
        self.begin_recap(false, cx);
    }

    /// [`Shell::open_recap`], for the sheet that comes before leaving Carve. False when there is
    /// nothing to review.
    pub(crate) fn begin_recap(&mut self, leaving: bool, cx: &mut Context<Self>) -> bool {
        let recap = self.settings.recap();
        if recap.is_empty() {
            return false;
        }
        // Everything checked, less what was left unchecked the last time the sheet was closed.
        let mut kept = Kept::all(&recap);
        for id in std::mem::take(&mut self.recap.left_out) {
            kept.set(&recap, &id, false);
        }
        self.recap.kept = kept;
        self.recap.error = None;
        self.recap.leaving = leaving;
        self.recap.scroll = ScrollHandle::new();
        self.recap.unfolded.clear();
        self.recap.selected = None;
        self.recap.selected_line = None;
        self.recap.focus_pending = self.on_carve_page();
        self.carve.discard_armed = false;
        self.changes_open = true;
        // The desktop shows what the sheet would save: the boxes found unchecked are off it.
        self.sync_previews_now(false, cx);
        cx.notify();
        true
    }

    /// Closes the sheet and gives the keyboard back to the root. The drafts stay as they are. A
    /// sheet that a close opened goes back to the editor: a `Restart Settings` waiting for that
    /// close is called off.
    pub fn close_recap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_prompt.is_some() {
            crate::instance::set_relaunch(None);
        }
        if self.changes_open {
            // What is unchecked stays so until the sheet opens again.
            let recap = self.settings.recap();
            self.recap.left_out = recap
                .items
                .iter()
                .filter(|item| !item.hidden && !self.recap.kept.contains(&item.id))
                .map(|item| item.id.clone())
                .collect();
            self.changes_open = false;
            self.carve.discard_armed = false;
            self.recap.leaving = false;
            self.recap.keeping = None;
            self.recap.error = None;
            // The Try on that waited for this Save waits no more: it is pressed again.
            self.library.try_on_after_save = None;
            // So does a `Restart gloof` or an update.
            self.after_recap = None;
            // The desktop shows every draft again, checked or not.
            self.sync_previews_now(false, cx);
            window.focus(&self.root_focus);
            cx.notify();
        }
    }

    /// Checks or unchecks a change; what it requires follows (unchecking a Dock unchecks the
    /// Effect that targets it).
    pub(crate) fn recap_toggle(&mut self, id: &RecapId, on: bool, cx: &mut Context<Self>) {
        let recap = self.settings.recap();
        self.recap.kept.set(&recap, id, on);
        self.recap.error = None;
        self.sync_previews_now(false, cx);
        cx.notify();
    }

    /// The box of a cluster (`Look: 3 values changed`): checks or unchecks all its values.
    pub(crate) fn recap_toggle_all(&mut self, ids: &[RecapId], on: bool, cx: &mut Context<Self>) {
        let recap = self.settings.recap();
        self.recap.kept.set_all(&recap, ids, on);
        self.recap.error = None;
        self.sync_previews_now(false, cx);
        cx.notify();
    }

    /// The chevron of a cluster of many values: shows or hides its values.
    pub(crate) fn recap_toggle_fold(&mut self, key: (String, String), cx: &mut Context<Self>) {
        if !self.recap.unfolded.remove(&key) {
            self.recap.unfolded.insert(key);
        }
        cx.notify();
    }

    /// The value of a change was pressed: the pane tells it. Nothing is checked or unchecked.
    pub(crate) fn recap_select(&mut self, id: RecapId, cx: &mut Context<Self>) {
        self.recap.selected = Some(id);
        self.recap.selected_line = None;
        cx.notify();
    }

    /// The value of one line of a change told as several (a setting of an Effect) was pressed: the
    /// pane tells that line.
    pub(crate) fn recap_select_line(&mut self, id: RecapId, line: usize, cx: &mut Context<Self>) {
        self.recap.selected = Some(id);
        self.recap.selected_line = Some(line);
        cx.notify();
    }

    /// `Open in dock-right` of the pane: the sheet closes, its boxes kept as they are, and the page
    /// of the setting opens on its row.
    pub(crate) fn recap_goto(&mut self, id: &RecapId, window: &mut Window, cx: &mut Context<Self>) {
        let Some((selection, appearance, key)) = self.settings.recap_destination(id) else {
            return;
        };
        self.close_recap(window, cx);
        if selection.is_root() {
            self.look_goto(selection, cx);
        } else if appearance {
            self.page_arrive(
                selection.object(),
                Some(&loof_settings_model::object_page::Section::Appearance),
                &key,
                cx,
            );
            self.look_goto(selection, cx);
        } else {
            self.page_open_in(selection, &key, cx);
        }
    }

    /// The box of a group heading: checks or unchecks the whole group.
    pub(crate) fn recap_toggle_group(&mut self, group: &str, cx: &mut Context<Self>) {
        let recap = self.settings.recap();
        self.recap.kept.toggle_group(&recap, group);
        self.recap.error = None;
        self.sync_previews_now(false, cx);
        cx.notify();
    }

    /// `Go back` of the Keep sheet: the Setup comes off, and the page stays where it is.
    pub(crate) fn recap_go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_recap(window, cx);
        self.library_go_back(cx);
    }

    /// `Save`: sends the checked changes; the others stay drafts.
    pub(crate) fn save_recap(&mut self, cx: &mut Context<Self>) {
        if self.recap.kept.is_empty() {
            return;
        }
        let kept = self.recap.kept.clone();
        self.save_with(
            loof_settings_model::save::SaveScope::All,
            crate::app::After::Nothing,
            Some(kept),
            cx,
        );
    }

    /// `Discard`: drops every draft. Opened by leaving Carve, it leaves.
    pub(crate) fn discard_recap(&mut self, cx: &mut Context<Self>) {
        self.recap.keeping = None;
        let leaving = std::mem::take(&mut self.recap.leaving);
        self.changes_open = false;
        self.recap.error = None;
        self.discard_all(cx);
        if leaving && self.mode == Mode::Compact {
            self.hide_carve(cx);
        }
        // Discarded rather than saved: the Setup that waited is tried on all the same.
        self.library_try_on_after_save(false, cx);
        // And a `Restart gloof` or an update goes on.
        self.run_after_recap(false, cx);
    }

    /// A save went through: the sheet closes. A sheet opened by leaving Carve leaves once nothing is
    /// left in the drafts; with changes left out, Carve stays.
    ///
    /// The Keep of a Setup returns its name: what was left unchecked goes back as it was, nothing
    /// stays a draft, and the Try on is over.
    pub(crate) fn recap_saved(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let leaving = std::mem::take(&mut self.recap.leaving);
        let kept_setup = self.recap.keeping.take();
        self.changes_open = false;
        self.recap.error = None;
        if kept_setup.is_some() {
            self.settings.discard_all();
            self.look.forget_history();
            self.settings.keep_try_on();
        }
        if leaving && self.mode == Mode::Compact && !self.settings.has_pending_changes() {
            self.hide_carve(cx);
        }
        kept_setup
    }

    // -----------------------------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------------------------

    /// The sheet: a veil over the window and the panel above the foot, against the right edge, as high
    /// as its changes need and no higher than the window. The toasts stand in its flow, over the
    /// panel: they hide neither the sheet nor the foot.
    pub(crate) fn render_recap_sheet(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let toasts = self.toasts.clone();
        let body = self.recap_body(t, cx);
        // The sheet leans on the right edge of the window, in both forms (owner's review of 26 Nov):
        // it no longer follows the centred column of the editor's page.
        let panel = div()
            .id("recap-panel")
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(self.recap_sheet_width()))
            .min_h_0()
            .max_h_full()
            .border_1()
            .border_color(t.colors.border)
            .rounded(px(t.radii.md))
            .bg(t.colors.overlay)
            .shadow(vec![t.shadows.overlay.clone()])
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(body);
        let veil = div()
            .id("recap-sheet")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .pt(px(t.spacing.md))
            .pb(px(crate::footer::footer_height(t) + t.spacing.md))
            .bg(t.colors.scrim)
            .occlude()
            // A click on the veil closes the sheet; the drafts stay.
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                entity.update(cx, |shell, cx| shell.close_recap(window, cx));
            });
        veil.items_end()
            .pl(px(t.spacing.md))
            .pr(px(RIGHT_GUTTER))
            .child(
                div()
                    .w_full()
                    .max_w(px(self.recap_sheet_width()))
                    .child(toasts),
            )
            .child(panel)
            .into_any_element()
    }

    /// The pane stands beside the list where there is room for both: the full window.
    fn recap_pane_beside(&self) -> bool {
        self.is_extended()
    }

    /// The widest the sheet gets: the list, and the pane beside it in the full window.
    fn recap_sheet_width(&self) -> f32 {
        if self.recap_pane_beside() {
            SHEET_MAX_WIDTH + PANE_WIDTH
        } else {
            SHEET_MAX_WIDTH
        }
    }

    /// The body of the sheet, the same in both modes: head, changes by object, foot.
    pub(crate) fn recap_body(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let recap = self.settings.recap();
        let kept = &self.recap.kept;
        let restarts = recap.restart_count(kept);
        let left_out = recap.left_out(kept);

        let close = {
            let entity = entity.clone();
            Button::icon_button("recap-close", Icon::Close)
                .ghost()
                .small()
                .tooltip("Close")
                .on_click(move |window, cx| {
                    entity.update(cx, |shell, cx| shell.close_recap(window, cx));
                })
        };
        let head = div()
            .flex()
            .flex_none()
            .items_start()
            .justify_between()
            .gap(px(t.spacing.lg))
            .px(px(t.spacing.xl))
            .py(px(t.spacing.lg))
            .border_b_1()
            .border_color(t.colors.border_subtle)
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(t.spacing.xxs))
                    .child(
                        div()
                            .text_size(px(t.typography.label))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_strong)
                            .child(SharedString::from(match &self.recap.keeping {
                                Some(name) => format!("Keep {name}"),
                                None => "Review before saving".to_owned(),
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(px(t.spacing.md))
                            .gap_y(px(t.spacing.xxs))
                            .text_size(px(t.typography.caption))
                            .text_color(t.colors.text_muted)
                            .child(SharedString::from(summary(
                                recap.kept_count(kept),
                                restarts,
                            )))
                            .when(left_out > 0, |line| {
                                line.child(chip(t, &format!("{left_out} left out"), true))
                            }),
                    ),
            )
            .child(close);

        let mut list = div()
            .flex()
            .flex_col()
            .px(px(t.spacing.xl))
            .pt(px(t.spacing.sm))
            .pb(px(t.spacing.lg));
        if recap.is_empty() {
            list = list.child(
                div()
                    .py(px(t.spacing.lg))
                    .text_size(px(t.typography.body))
                    .text_color(t.colors.text_muted)
                    .child("Nothing to review."),
            );
        }
        let mut index = 0;
        for (slot, (group, _)) in recap.groups().into_iter().enumerate() {
            let mut section = div()
                .flex()
                .flex_col()
                .pt(px(t.spacing.md))
                .child(self.recap_group_head(t, &entity, &recap, group, slot));
            for row in recap.rows(group) {
                section = section.child(match row {
                    // A value alone: the line of a value, as under a parent.
                    Row::Item(item) if item.value.is_some() => {
                        let detail = item.value.as_ref().expect("checked above");
                        let (id, open) = (item.id.clone(), item.id.clone());
                        let (toggle_entity, select_entity) = (entity.clone(), entity.clone());
                        div()
                            .pl(px(16. + t.spacing.md))
                            .py(px(t.spacing.xxs))
                            .child(value_row(
                                t,
                                index * 1000,
                                detail,
                                kept.contains(&item.id),
                                self.recap.selected.as_ref() == Some(&item.id),
                                item.cost == Cost::Restart,
                                true,
                                Rc::new(move |next, cx| {
                                    toggle_entity
                                        .update(cx, |shell, cx| shell.recap_toggle(&id, next, cx));
                                }),
                                Rc::new(move |cx| {
                                    let open = open.clone();
                                    select_entity
                                        .update(cx, |shell, cx| shell.recap_select(open, cx));
                                }),
                            ))
                            .into_any_element()
                    }
                    Row::Item(item) => {
                        let id = item.id.clone();
                        let toggle_entity = entity.clone();
                        let (open, select_entity) = (item.id.clone(), entity.clone());
                        // The lines behind a change told as several (the settings of an Effect):
                        // each has its value at the end of its line, old then new, and a press on
                        // it fills the pane, as every other line of the sheet (owner's review of
                        // 26 Nov). The box is the change's: its text checks it.
                        let checked = kept.contains(&item.id);
                        let values: Vec<AnyElement> = item
                            .details
                            .iter()
                            .enumerate()
                            .map(|(line, detail)| {
                                let (id, open) = (item.id.clone(), item.id.clone());
                                let (toggle_entity, select_entity) =
                                    (entity.clone(), entity.clone());
                                value_row(
                                    t,
                                    index * 1000 + line,
                                    detail,
                                    checked,
                                    self.recap.selected.as_ref() == Some(&item.id)
                                        && self.recap.selected_line == Some(line),
                                    false,
                                    false,
                                    Rc::new(move |next, cx| {
                                        toggle_entity.update(cx, |shell, cx| {
                                            shell.recap_toggle(&id, next, cx)
                                        });
                                    }),
                                    Rc::new(move |cx| {
                                        let open = open.clone();
                                        select_entity.update(cx, |shell, cx| {
                                            shell.recap_select_line(open, line, cx)
                                        });
                                    }),
                                )
                            })
                            .collect();
                        self.recap_row(
                            t,
                            RecapLine {
                                sentence: item.sentence.clone(),
                                checked: checked.into(),
                                removes: item.removes,
                                restarts: item.cost == Cost::Restart,
                                details: Vec::new(),
                                values,
                                fold: None,
                                count: None,
                                selected: self.recap.selected.as_ref() == Some(&item.id)
                                    && self.recap.selected_line.is_none(),
                                // A change with lines has their values to press: no `i`.
                                info: item.details.is_empty().then(|| -> Fold {
                                    Rc::new(move |cx| {
                                        let open = open.clone();
                                        select_entity
                                            .update(cx, |shell, cx| shell.recap_select(open, cx));
                                    })
                                }),
                                toggle: Rc::new(move |next, cx| {
                                    toggle_entity
                                        .update(cx, |shell, cx| shell.recap_toggle(&id, next, cx));
                                }),
                            },
                            index,
                        )
                    }
                    Row::Cluster(cluster) => {
                        self.recap_cluster_row(t, &entity, group, &cluster, index)
                    }
                });
                index += 1;
            }
            list = list.child(section);
        }
        let scroll = ScrollArea::new("recap-scroll")
            .track_scroll(&self.recap.scroll)
            .end_space(0.)
            .flex_shrink()
            .min_h_0()
            .child(list);
        // The list and the pane of the value pressed: side by side in the full window, the
        // pane under the list in the column, and only once a value is pressed there.
        let beside = self.recap_pane_beside();
        let pane = self.recap_pane(t, &entity, &recap, beside);
        let middle = if beside {
            div()
                .flex()
                .flex_shrink()
                .min_h_0()
                // The list has a width of its own, so that its height is known before it is laid out:
                // a list measured with no width does not wrap its lines, comes out shorter than it
                // is, and scrolls in a sheet that had room to grow (owner's review of 26 Nov).
                .child(
                    div()
                        .w(px(SHEET_MAX_WIDTH))
                        .flex_shrink()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(scroll),
                )
                .children(pane)
        } else {
            div()
                .flex()
                .flex_col()
                .flex_shrink()
                .min_h_0()
                .child(scroll)
                .children(pane)
        };

        // `Discard` is not a button of this sheet (owner's review of 26 Nov): beside boxes it
        // does not say whether it drops what is checked or everything. The sheet offers the way
        // back to the editor, with every change kept; `Discard` stays in the foot of the window.
        // Two sheets keep a way out of their own: the Keep of a Setup (`Go back` takes the Setup
        // off), and the sheet that comes before leaving the editor, whose `Discard all` leaves.
        let entity_back = entity.clone();
        let back = Button::new("recap-continue", "Continue customizing")
            .ghost()
            .disabled(self.busy())
            .on_click(move |window, cx| {
                entity_back.update(cx, |shell, cx| shell.close_recap(window, cx))
            })
            .into_any_element();
        let discard = if self.recap.keeping.is_some() {
            let entity = entity.clone();
            Some(
                Button::new("recap-go-back", "Go back")
                    .ghost()
                    .disabled(self.busy())
                    .on_click(move |window, cx| {
                        entity.update(cx, |shell, cx| shell.recap_go_back(window, cx))
                    })
                    .into_any_element(),
            )
        } else if self.recap.leaving {
            Some(self.discard_button("recap-discard", "recap-discard-slot", cx))
        } else {
            None
        };
        let mut save = Button::new("recap-save", "Save")
            .primary()
            .disabled(!self.can_save() || kept.is_empty())
            .on_click(move |_, cx| entity.update(cx, |shell, cx| shell.save_recap(cx)));
        if restarts > 0 {
            save = save.icon(Icon::Restart);
        }
        let note = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(t.spacing.xs))
            .text_size(px(t.typography.caption))
            .text_color(t.colors.text_muted)
            .when(restarts > 0, |note| {
                note.child(icon(Icon::Restart, px(12.)).text_color(t.cost.restart))
                    .child("Saving restarts the shell.")
            });
        let foot = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(t.spacing.md))
            .pl(px(t.spacing.xl))
            // `Save` of the sheet sits above `Save` of the foot: the gutter of the page, less what
            // lies between the window and the button (the gutter and the border of the sheet).
            .pr(px(t.spacing.page_padding - RIGHT_GUTTER - 1.))
            .py(px(t.spacing.lg))
            .border_t_1()
            .border_color(t.colors.border_subtle)
            .when_some(self.recap.error.clone(), |foot, error| {
                foot.child(
                    div()
                        .text_size(px(t.typography.body))
                        .text_color(t.colors.danger)
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(t.spacing.md))
                    .child(note)
                    .children(discard)
                    .child(back)
                    .child(save),
            );

        div()
            .flex()
            .flex_col()
            .min_h_0()
            .child(head)
            .child(middle)
            .child(foot)
            .into_any_element()
    }

    /// The pane of the change whose value was pressed: what it is, what it applies to, what it was
    /// and is, and `Why this value` for a value of the Theme. Beside the list it always stands, with a
    /// sentence while nothing is pressed; under the list it comes with the first press.
    fn recap_pane(
        &self,
        t: &Tokens,
        entity: &Entity<Self>,
        recap: &Recap,
        beside: bool,
    ) -> Option<AnyElement> {
        let c = t.colors;
        let item = self.recap.selected.as_ref().and_then(|id| recap.item(id));
        if item.is_none() && !beside {
            return None;
        }
        let frame = div()
            .id("recap-pane")
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            .p(px(t.spacing.lg))
            .border_color(c.border_subtle)
            .text_size(px(t.typography.small))
            .text_color(c.text);
        let frame = if beside {
            frame.flex_none().w(px(PANE_WIDTH)).border_l_1()
        } else {
            frame.flex_none().border_t_1()
        };
        let Some(item) = item else {
            return Some(
                frame
                    .text_color(c.text_muted)
                    .child(PANE_EMPTY)
                    .into_any_element(),
            );
        };
        let fact = |label: &'static str, what: AnyElement| {
            div()
                .flex()
                .items_start()
                .gap(px(t.spacing.md))
                .child(
                    div()
                        .flex_none()
                        .w(px(72.))
                        .text_color(c.text_muted)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(c.text_strong)
                        .child(what),
                )
        };
        let words = |text: &str| {
            div()
                .child(SharedString::from(text.to_owned()))
                .into_any_element()
        };
        // The line pressed of a change told as several, else the value of the change.
        let shown = self
            .recap
            .selected_line
            .and_then(|line| item.details.get(line))
            .or(item.value.as_ref());
        let (title, crumb) = match shown {
            Some(detail) if detail.path.is_empty() => (detail.label.clone(), item.group.clone()),
            Some(detail) => (
                detail.label.clone(),
                format!("{} \u{203a} {}", item.group, detail.path),
            ),
            None => (item.sentence.clone(), item.group.clone()),
        };
        let mut pane = frame
            .child(
                div()
                    .text_size(px(t.typography.label))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_strong)
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .pb(px(t.spacing.xs))
                    .text_color(c.text_muted)
                    .child(SharedString::from(crumb)),
            )
            .child(fact("Applies to", words(&item.scope)));
        if let Some(detail) = shown {
            pane = pane
                .child(fact(
                    "Was",
                    side_value(t, &detail.before, detail.before_swatch.as_deref()),
                ))
                .child(fact(
                    "Now",
                    side_value(t, &detail.after, detail.after_swatch.as_deref()),
                ));
        }
        if item.cost == Cost::Restart {
            pane = pane.child(fact("Saving it", words("Restarts the shell")));
        }
        // The lines of the change, when none of them is the one told.
        if shown.is_none() {
            for detail in &item.details {
                pane = pane.child(detail_line(t, detail, c.text));
            }
        }
        if let Some(why) = self.settings.recap_why(&item.id) {
            pane = pane.child(
                div()
                    .pt(px(t.spacing.sm))
                    .text_size(px(t.typography.caption))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_muted)
                    .child(loof_settings_model::all_settings::WHY_TITLE),
            );
            for line in &why.lines {
                let mark = if line.used {
                    Some((loof_settings_model::all_settings::USED, c.info))
                } else if line.off {
                    Some((loof_settings_model::all_settings::OFF, c.text_muted))
                } else {
                    None
                };
                pane = pane.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(t.spacing.sm))
                        .px(px(t.spacing.sm))
                        .py(px(t.spacing.xs))
                        .rounded(px(t.radii.md))
                        .border_1()
                        .border_color(if line.used {
                            c.control_border_selected
                        } else {
                            c.border_subtle
                        })
                        .when(line.off, |line| line.opacity(0.6))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(if line.used { c.text_strong } else { c.text })
                                .child(SharedString::from(line.label.clone())),
                        )
                        .children(mark.map(|(words, color)| {
                            div()
                                .flex_none()
                                .text_size(px(t.typography.caption))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(color)
                                .child(words)
                        }))
                        .child(match &line.value {
                            Some(value) => side_value(t, &value.text, value.swatch.as_deref()),
                            None => div()
                                .text_color(c.text_faint)
                                .child(loof_settings_model::all_settings::NOT_SET)
                                .into_any_element(),
                        }),
                );
            }
        }
        // `Open in dock-right`: the page of the setting, on its row. The boxes wait.
        if let Some((selection, _, _)) = self.settings.recap_destination(&item.id) {
            let link = loof_gpui_kit::link::colors(t);
            let (entity, id) = (entity.clone(), item.id.clone());
            pane = pane.child(
                div()
                    .flex()
                    .pt(px(t.spacing.sm))
                    .child(loof_gpui_kit::focus::activatable_row(
                        div()
                            .id("recap-pane-open")
                            .flex()
                            .items_center()
                            .gap(px(t.spacing.xs))
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .rounded(px(t.radii.sm))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(link.rest)
                            .hover(move |style| style.text_color(link.hover))
                            .child(icon(Icon::External, px(12.)).text_color(link.rest))
                            .child(SharedString::from(format!(
                                "Open in {}",
                                self.carve_selection_title(&selection)
                            ))),
                        t,
                        move |window, cx| {
                            let id = id.clone();
                            entity.update(cx, |shell, cx| shell.recap_goto(&id, window, cx));
                        },
                    )),
            );
        }
        Some(pane.into_any_element())
    }

    /// The heading of a group: the box that checks or unchecks all of it (a dash when only some is
    /// checked), and the name of the object. A click on the name is a click on the box.
    fn recap_group_head(
        &self,
        t: &Tokens,
        entity: &Entity<Self>,
        recap: &loof_settings_model::recap::Recap,
        group: &str,
        slot: usize,
    ) -> AnyElement {
        let checked = match recap.group_state(&self.recap.kept, group) {
            GroupState::All => Checked::Yes,
            GroupState::None => Checked::No,
            GroupState::Some => Checked::Mixed,
        };
        let toggle = {
            let (entity, group) = (entity.clone(), group.to_owned());
            move |cx: &mut gpui::App| {
                entity.update(cx, |shell, cx| shell.recap_toggle_group(&group, cx));
            }
        };
        let by_box = toggle.clone();
        div()
            .id(("recap-group", slot))
            .flex()
            .items_center()
            .gap(px(t.spacing.md))
            .pb(px(t.spacing.xxs))
            .child(
                Checkbox::new(("recap-group-check", slot), checked)
                    .on_toggle(move |_, _, cx| by_box(cx)),
            )
            .child(
                div()
                    .id(("recap-group-name", slot))
                    .cursor_pointer()
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_strong)
                    .on_click(move |_, _, cx| toggle(cx))
                    .child(SharedString::from(group.to_owned())),
            )
            .into_any_element()
    }

    /// The line of a cluster of values: the dash when only some are checked, the sentence that sums
    /// them up (`Appearance: 2 of 3 values` once some are left out), and each value under it with a box
    /// of its own. Beyond four values, they hide behind a chevron.
    fn recap_cluster_row(
        &self,
        t: &Tokens,
        entity: &Entity<Self>,
        group: &str,
        cluster: &Cluster<'_>,
        index: usize,
    ) -> AnyElement {
        let ids = cluster.ids();
        let kept = &self.recap.kept;
        let key = (group.to_owned(), cluster.label.to_owned());
        // A parent always has its chevron: beyond four values it opens folded, and the
        // chevron flips what it opened as.
        let open = !self.recap.unfolded.contains(&key);
        let fold = {
            let entity = entity.clone();
            let key = key.clone();
            let fold: Fold = Rc::new(move |cx| {
                let key = key.clone();
                entity.update(cx, |shell, cx| shell.recap_toggle_fold(key, cx));
            });
            Some((open, fold))
        };
        let values = if open {
            cluster
                .items
                .iter()
                .enumerate()
                .filter_map(|(slot, item)| {
                    let detail = item.value.as_ref()?;
                    let (id, open) = (item.id.clone(), item.id.clone());
                    let (entity, select_entity) = (entity.clone(), entity.clone());
                    let toggle: Toggle = Rc::new(move |next, cx| {
                        entity.update(cx, |shell, cx| shell.recap_toggle(&id, next, cx));
                    });
                    let select: Fold = Rc::new(move |cx| {
                        let open = open.clone();
                        select_entity.update(cx, |shell, cx| shell.recap_select(open, cx));
                    });
                    Some(value_row(
                        t,
                        index * 1000 + slot,
                        detail,
                        kept.contains(&item.id),
                        self.recap.selected.as_ref() == Some(&item.id),
                        item.cost == Cost::Restart,
                        true,
                        toggle,
                        select,
                    ))
                })
                .collect()
        } else {
            Vec::new()
        };
        let toggle_entity = entity.clone();
        self.recap_row(
            t,
            RecapLine {
                sentence: cluster.sentence_for(kept),
                checked: match cluster.state(kept) {
                    GroupState::All => Checked::Yes,
                    GroupState::None => Checked::No,
                    GroupState::Some => Checked::Mixed,
                },
                removes: false,
                restarts: cluster.restarts(),
                details: Vec::new(),
                values,
                fold,
                // A parent says how many values it holds, apart from its sentence.
                count: cluster.parent.map(|_| cluster.count_for(kept)),
                selected: false,
                info: None,
                toggle: Rc::new(move |next, cx| {
                    toggle_entity.update(cx, |shell, cx| shell.recap_toggle_all(&ids, next, cx));
                }),
            },
            index,
        )
    }

    /// A change: its box, its sentence, and what it reaches. A change that restarts the shell
    /// carries the cost mark.
    fn recap_row(&self, t: &Tokens, line: RecapLine, index: usize) -> AnyElement {
        let RecapLine {
            sentence,
            checked,
            removes,
            restarts,
            details,
            values,
            fold,
            count,
            selected,
            info,
            toggle,
        } = line;
        let parent = fold.is_some();
        let by_box = toggle.clone();
        // A click on the sentence is a click on the box: a box that is not fully checked checks.
        let next = checked.toggled();
        // The line: a box, the sentence with its cost mark close after it, and the scope on the right.
        let sentence = div()
            .id(("recap-sentence", index))
            .flex_none()
            .max_w_full()
            .cursor_pointer()
            .text_size(px(t.typography.body))
            // A parent reads as one: the weight of a heading.
            .when(parent, |sentence| {
                sentence.font_weight(FontWeight::SEMIBOLD)
            })
            // An object taken off the desktop reads in `danger` while it is checked.
            .text_color(match (checked, removes) {
                (Checked::Yes, true) => t.colors.danger,
                (Checked::Yes | Checked::Mixed, false) => t.colors.text,
                (_, _) => t.colors.text_muted,
            })
            .on_click(move |_, _, cx| toggle(next, cx))
            .child(SharedString::from(sentence));
        // A bare glyph after the sentence, as after the label of a row (DS: not a pill).
        let cost = restarts.then(|| {
            let cost = kit_cost(Cost::Restart);
            div()
                .id(("recap-cost", index))
                .flex_none()
                .pt(px(2.))
                .child(icon(cost.icon(), px(13.)).text_color(cost.color(t)))
                .tooltip(tooltip_text(cost.label()))
        });
        // The chevron of a cluster of many values: they show or hide under the line.
        let chevron = fold.map(|(open, fold)| {
            div()
                .id(("recap-fold", index))
                .flex_none()
                .pt(px(2.))
                .cursor_pointer()
                .on_click(move |_, _, cx| fold(cx))
                // An icon takes its own colour, never its parent's: without it the chevron was
                // drawn in no colour at all, and a folded parent looked like a plain line.
                .child(
                    icon(
                        if open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        },
                        px(13.),
                    )
                    .text_color(t.colors.text),
                )
                .tooltip(tooltip_text(if open {
                    "Hide the values"
                } else {
                    "Show the values"
                }))
        });
        // `5 values`, `2 of 5 values`: what a parent holds, after its sentence.
        let count = count.map(|count| {
            div()
                .flex_none()
                .pt(px(2.))
                .text_size(px(t.typography.caption))
                .text_color(t.colors.text_muted)
                .whitespace_nowrap()
                .child(SharedString::from(count))
        });
        // A change that is no value has no value to press: a quiet `i` opens the pane.
        let info = info.map(|select| {
            let c = t.colors;
            loof_gpui_kit::focus::activatable_row(
                div()
                    .id(("recap-info", index))
                    .flex_none()
                    .pt(px(2.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .rounded(px(t.radii.sm))
                    .hover(move |style| style.bg(c.control_bg_hover))
                    .child(icon(Icon::Info, px(13.)).text_color(if selected {
                        c.accent_text
                    } else {
                        c.text_muted
                    }))
                    .tooltip(tooltip_text("What it applies to")),
                t,
                move |_, cx| select(cx),
            )
        });
        // The values of a parent hang under it, behind a hairline.
        let values = (!values.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .mt(px(t.spacing.xxs))
                .pl(px(t.spacing.md))
                .border_l_1()
                .border_color(t.colors.border)
                .children(values)
        });
        div()
            .id(("recap-row", index))
            .w_full()
            .flex()
            .items_start()
            .gap(px(t.spacing.md))
            .py(px(t.spacing.xs))
            // The rows hang under the box of their heading: a box and its gap.
            .pl(px(16. + t.spacing.md))
            // The box is a hair lower than the first line of the sentence.
            .child(
                div().flex_none().pt(px(1.)).child(
                    Checkbox::new(("recap-check", index), checked)
                        .on_toggle(move |next, _, cx| by_box(next, cx)),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(t.spacing.xxs))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(t.spacing.xs))
                            .child(sentence)
                            .children(count)
                            .children(cost)
                            .children(chevron)
                            .children(info),
                    )
                    .children(
                        details
                            .iter()
                            .map(|detail| detail_line(t, detail, t.colors.text_muted)),
                    )
                    .children(values),
            )
            .into_any_element()
    }
}

/// One line of the sheet, an item or a cluster of values: what [`Shell::recap_row`] draws.
struct RecapLine {
    sentence: String,
    checked: Checked,
    removes: bool,
    restarts: bool,
    details: Vec<RecapDetail>,
    /// The values of a cluster, each with its box, under the sentence.
    values: Vec<AnyElement>,
    /// The chevron of a parent: whether its values show, and what shows or hides them.
    fold: Option<(bool, Fold)>,
    /// `5 values`: what a parent holds, after its sentence.
    count: Option<String>,
    /// The pane tells this line.
    selected: bool,
    /// What opens the pane on a change that has no value to press.
    info: Option<Fold>,
    /// Checks (`true`) or unchecks what the line stands for.
    toggle: Toggle,
}

/// What a box does when it is set: the change it stands for is checked or unchecked.
type Toggle = Rc<dyn Fn(bool, &mut gpui::App)>;

/// What the chevron of a cluster does: its values show or hide.
type Fold = Rc<dyn Fn(&mut gpui::App)>;

/// A value with its own box, or a line of a change that has one box (`boxed` false):
/// its path in `text_muted`, its name, then its value as a button. A click on the name is a click on its box; a click on the value opens the pane and
/// checks nothing. `text` while it is checked, `text_muted` once it is left out.
#[allow(clippy::too_many_arguments)]
fn value_row(
    t: &Tokens,
    slot: usize,
    detail: &RecapDetail,
    checked: bool,
    selected: bool,
    restarts: bool,
    boxed: bool,
    toggle: Toggle,
    select: Fold,
) -> AnyElement {
    let c = t.colors;
    let by_box = toggle.clone();
    let ink = if checked { c.text } else { c.text_muted };
    let path = (!detail.path.is_empty()).then(|| {
        div()
            .text_color(c.text_muted)
            .child(SharedString::from(format!("{} \u{203a}", detail.path)))
    });
    let value = loof_gpui_kit::focus::activatable_row(
        div()
            .id(("recap-value-open", slot))
            .flex_none()
            .max_w(gpui::relative(0.6))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(t.spacing.xs))
            .px(px(t.spacing.sm))
            .py(px(1.))
            .rounded(px(t.radii.control))
            // A dim ground says it can be pressed; no outline (owner's review of 26 Nov).
            .bg(if selected {
                c.control_bg_selected
            } else {
                c.raised
            })
            .text_size(px(t.typography.small))
            .text_color(ink)
            .hover(move |style| style.bg(c.control_bg_hover))
            .child(side_value(
                t,
                &detail.before,
                detail.before_swatch.as_deref(),
            ))
            .child("\u{2192}")
            .child(side_value(t, &detail.after, detail.after_swatch.as_deref()))
            .tooltip(tooltip_text("Where this value comes from")),
        t,
        move |_, cx| select(cx),
    );
    div()
        .id(("recap-value", slot))
        .flex()
        .items_center()
        .gap(px(t.spacing.md))
        .py(px(2.))
        .rounded(px(t.radii.sm))
        .when(selected, |row| row.bg(c.control_bg_selected))
        // A line of a change that has one box for all its lines carries none (`boxed` false).
        .children(boxed.then(|| {
            Checkbox::new(("recap-value-check", slot), checked)
                .on_toggle(move |next, _, cx| by_box(next, cx))
        }))
        .child(
            div()
                .id(("recap-value-text", slot))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_wrap()
                .gap_x(px(t.spacing.xs))
                .cursor_pointer()
                .text_size(px(t.typography.small))
                .text_color(ink)
                .on_click(move |_, _, cx| toggle(!checked, cx))
                .children(path)
                .child(SharedString::from(detail.label.clone())),
        )
        // Saving this value restarts the shell: the same glyph as after a sentence.
        .children(restarts.then(|| {
            let cost = kit_cost(Cost::Restart);
            div()
                .id(("recap-value-cost", slot))
                .flex_none()
                .child(icon(cost.icon(), px(13.)).text_color(cost.color(t)))
                .tooltip(tooltip_text(cost.label()))
        }))
        .child(value)
        .into_any_element()
}

/// One side of a value: its swatch when it is a colour, then its words.
fn side_value(t: &Tokens, text: &str, swatch: Option<&str>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(t.spacing.xxs))
        .children(swatch.and_then(parse_hex).map(|color| {
            div()
                .flex_none()
                .size(px(10.))
                .rounded(px(3.))
                .border_1()
                .border_color(t.colors.border)
                .bg(gpui::Hsla::from(color))
        }))
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

/// A value behind a sentence that sums several up, in the form of a sentence that changes one:
/// `Palette · Primary: ■ #b853ca → ■ #e8584f`, a colour shown by its swatch beside its value.
fn detail_line(t: &Tokens, detail: &RecapDetail, ink: gpui::Hsla) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(t.spacing.xs))
        .text_size(px(t.typography.small))
        .text_color(ink)
        .child(SharedString::from(format!("{}:", detail.name())))
        .child(side_value(
            t,
            &detail.before,
            detail.before_swatch.as_deref(),
        ))
        .child("\u{2192}")
        .child(side_value(t, &detail.after, detail.after_swatch.as_deref()))
        .into_any_element()
}

/// A small pill: the count of the changes left out.
fn chip(t: &Tokens, text: &str, emphasis: bool) -> AnyElement {
    div()
        .flex_none()
        .px(px(t.spacing.md))
        .py(px(1.))
        .rounded(px(t.radii.pill))
        .border_1()
        .border_color(if emphasis {
            t.colors.warn
        } else {
            t.colors.border_subtle
        })
        .bg(t.colors.raised)
        .text_size(px(t.typography.caption))
        .text_color(if emphasis {
            t.colors.warn
        } else {
            t.colors.text_muted
        })
        .whitespace_nowrap()
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_counts_the_checked_changes_and_the_restarts() {
        assert_eq!(summary(0, 0), "Nothing checked");
        assert_eq!(summary(1, 0), "1 change");
        assert_eq!(summary(5, 0), "5 changes");
        assert_eq!(summary(5, 1), "5 changes · 1 restarts the shell");
        assert_eq!(summary(5, 2), "5 changes · 2 restart the shell");
    }
}
