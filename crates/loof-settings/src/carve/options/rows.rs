//! The row of Carve's Options face, on the anatomy of the Look face's.
//!
//! ```text
//! Thickness ●                                     [──●── 96 px]     name and its one sign, control
//! ```
//!
//! The name is the **target of the window of the row** ([`crate::carve::row_window`]): one
//! sign after it when the row has something to signal, and a click opens the window that says what
//! the setting is, where its value comes from, what it costs and how to take a change back. Nothing
//! is written under a row about that, and no mark, no help icon and no cost mark stands by it.
//!
//! The control sits in the column of the row, except what needs the width, which goes under it
//! ([`crate::objects::fields::needs_the_width`]). An Effect row and a Launcher row are targets
//! of their window too; a row that is no setting keeps its plain label and, at most, its `?`.
//!
//! [`Shell::opt_field_row`] turns a row of the model's plan into this row, with the control of the
//! Objects pages ([`Shell::obj_field_control`]) and the same gestures.

use gpui::{AnyElement, Context, FontWeight, IntoElement, SharedString, div, prelude::*, px};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::inherit_mark::MarkAct;
use loof_settings_model::object_page::option_section;
use loof_settings_model::objects::Field;
use loof_settings_model::options::{PlanField, Target};
use loof_settings_model::row_window::RowState;
use serde_json::Value;

use crate::app::Shell;
use crate::carve::arrival::{Arrived, arrived_row};
use crate::carve::look::row_view::layout::{CONTROL, GAP, MARK, MIN_HEIGHT};
use crate::carve::row_window::real::config_row_id;
use crate::objects::fields::RowCtx;
use crate::objects::fields::needs_the_width;

/// What a row is made of; [`Row::render`] draws it.
pub(crate) struct Row {
    pub id: SharedString,
    pub label: SharedString,
    /// The target of the row's window ([`Shell::config_row_target`]): its name and its one sign,
    /// in the place of the plain label. A row that is no setting has one too, which says
    /// what the row is ([`Shell::plain_row_target`]): no `?` stands by a name.
    pub name: Option<AnyElement>,
    /// A short sentence under the label: what a row that does not apply needs, never where a value
    /// comes from.
    pub hint: Option<SharedString>,
    pub control: AnyElement,
    /// The control sits on the label's line instead of under it.
    pub inline: bool,
    /// On the label's line, in the width of the column of the row.
    pub column: bool,
    /// The column holds a slider: it takes the room the row leaves, up to a longest track, on a
    /// column common to the page.
    pub grows: bool,
    pub warning: Option<SharedString>,
    pub error: Option<SharedString>,
    /// The row does not apply now (its `when` fails): the label is muted.
    pub muted: bool,
    /// The row `Open in…` led to: it pulses, then wears a rule on its left until the pointer or the
    /// keyboard goes elsewhere ([`crate::carve::arrival`]).
    pub arrived: Option<Arrived>,
    /// What keeps the row in place while it is being set.
    pub anchoring: Option<crate::carve::anchor::Anchoring>,
}

impl Row {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        control: AnyElement,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            name: None,
            hint: None,
            control,
            inline: false,
            column: false,
            grows: false,
            warning: None,
            error: None,
            muted: false,
            arrived: None,
            anchoring: None,
        }
    }

    pub fn inline(mut self, inline: bool) -> Self {
        self.inline = inline;
        self
    }

    /// In the column of the row: a slider, a list, a segment.
    pub fn in_column(mut self) -> Self {
        self.inline = true;
        self.column = true;
        self
    }

    /// The column of the row holds a slider: see [`Row::grows`]. Only a row in the column grows.
    pub fn growing(mut self, grows: bool) -> Self {
        self.grows = grows && self.column;
        self
    }

    pub fn render(self, t: &Tokens) -> AnyElement {
        let c = &t.colors;
        let id = self.id.clone();
        let group = SharedString::from(format!("row-{id}"));
        let under = self.hint.map(|hint| {
            div()
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.small))
                .line_height(px(14.))
                .text_color(c.text_muted)
                .child(hint)
        });
        let label = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(t.typography.label))
            .text_color(if self.muted { c.text_muted } else { c.text })
            // The label never gives its room to the words of the row: they are cut first.
            .child(match self.name {
                Some(name) => div().flex_shrink_0().child(name),
                None => div().flex_shrink_0().whitespace_nowrap().child(self.label),
            });
        let heading = if self.grows {
            crate::carve::look::row_view::layout::slider_label(div())
        } else {
            div().flex_1().min_w_0()
        }
        .flex()
        .flex_col()
        .gap(px(1.))
        .child(label)
        .children(under);
        let mut top = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(GAP))
            .child(heading);
        let mut below = None;
        if self.column {
            let cell = if self.grows {
                crate::carve::look::row_view::layout::slider_cell(div())
            } else {
                div().flex_none().w(px(CONTROL))
            };
            top = top.child(cell.child(self.control));
        } else if self.inline {
            top = top.child(div().flex_none().child(self.control));
        } else {
            // A row of its own that fills: its width is the row's, not a percentage of it.
            below = Some(
                div()
                    .w_full()
                    .pl(px(MARK + GAP))
                    .flex()
                    .child(div().flex_1().min_w_0().child(self.control)),
            );
        }
        let row = div()
            .id(id)
            .group(group)
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(6.))
            .min_h(px(MIN_HEIGHT))
            .py(px(4.))
            .border_b_1()
            .border_color(c.border_subtle)
            .hover(|row| row.bg(c.control_bg_hover))
            .child(top)
            .children(below)
            .children(self.warning.map(|warning| {
                div()
                    .pl(px(MARK + GAP))
                    .text_size(px(t.typography.caption))
                    .text_color(c.warn)
                    .child(warning)
            }))
            .children(self.error.map(|error| {
                div()
                    .pl(px(MARK + GAP))
                    .text_size(px(t.typography.caption))
                    .text_color(c.danger)
                    .child(error)
            }));
        let row = match self.anchoring {
            Some(anchoring) => crate::carve::anchor::anchored_row(row, anchoring),
            None => row,
        };
        arrived_row(row, self.arrived, t)
    }
}

/// The title of a [`section`].
pub(super) fn section_title(t: &Tokens, title: &str) -> gpui::Div {
    div()
        .pt(px(10.))
        .pb(px(4.))
        .text_size(px(t.typography.label))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text_strong)
        .child(SharedString::from(title.to_owned()))
}

/// A titled group of rows; the title is left out when there is a single, anonymous group.
pub(super) fn section(
    t: &Tokens,
    id: impl Into<SharedString>,
    title: Option<&str>,
    rows: Vec<AnyElement>,
) -> Option<AnyElement> {
    if rows.is_empty() {
        return None;
    }
    Some(
        div()
            .id(id.into())
            .w_full()
            .flex()
            .flex_col()
            .children(title.map(|title| section_title(t, title)))
            .children(rows)
            .into_any_element(),
    )
}

/// A control that keeps its own width on the label's line: a switch, and the drawings of the edges.
fn keeps_its_width(field: &loof_settings_model::objects::Field) -> bool {
    field.kind == "bool" || (field.visual && field.key == "edge")
}

impl Shell {
    /// The mark of the configuration row `field` at the place `target`: what the dots of a folded
    /// section and of a folded part read. The Bars or Docks that keep their own value are read once
    /// per page ([`PageUi`](super::page)), or here for a row drawn outside one.
    pub(crate) fn opt_field_mark(
        &mut self,
        target: &Target,
        field: &Field,
    ) -> Option<loof_settings_model::inherit_mark::InheritMark> {
        match &self.carve.page.keepers {
            Some((of, keepers)) if of == target => {
                self.settings.config_mark(target, field, keepers)
            }
            _ => {
                let keepers = self.settings.config_keepers(target);
                self.settings.config_mark(target, field, &keepers)
            }
        }
    }

    /// The one sign of the configuration row `field` at the place `target`. The Bars or Docks
    /// that keep their own value are read once per page ([`PageUi`](super::page)), or here for a
    /// row drawn outside one.
    pub(crate) fn opt_config_sign(&mut self, target: &Target, field: &Field) -> Option<RowState> {
        match &self.carve.page.keepers {
            Some((of, keepers)) if of == target => {
                self.settings.config_row_sign(target, field, keepers)
            }
            _ => {
                let keepers = self.settings.config_keepers(target);
                self.settings.config_row_sign(target, field, &keepers)
            }
        }
    }

    /// An action of the window of the configuration row `key` at the place `target` that is an
    /// action of the mark of its inheritance.
    pub(crate) fn opt_mark_act(
        &mut self,
        target: &Target,
        key: &str,
        act: &MarkAct,
        cx: &mut Context<Self>,
    ) {
        match act {
            MarkAct::UseParent => self.obj_write_field(target, key, None, cx),
            MarkAct::MakeUse(holder) => match target {
                // All the Docks of a module: the module of that Dock, wherever it is placed there.
                Target::KindModuleDefaults { module_type, .. } => {
                    for place in self.settings.module_keepers_in(holder, module_type, key) {
                        self.obj_write_field(&place, key, None, cx);
                    }
                }
                _ => {
                    let place = Target::Instance(holder.kind, holder.name.clone());
                    self.obj_write_field(&place, key, None, cx);
                }
            },
            MarkAct::OpenIn(holder) => match target {
                Target::KindModuleDefaults { module_type, .. } => {
                    // The first module of that Dock that keeps its own value, on its row.
                    let Some(place) = self
                        .settings
                        .module_keepers_in(holder, module_type, key)
                        .into_iter()
                        .next()
                    else {
                        return;
                    };
                    let Target::Occurrence {
                        kind,
                        name,
                        zone,
                        index,
                    } = &place
                    else {
                        return;
                    };
                    self.row_window_follow(config_row_id(&place, key));
                    let selection = Selection::new(Object::module(
                        *kind,
                        name.clone(),
                        *zone,
                        *index,
                        module_type.clone(),
                    ))
                    .designated();
                    self.page_open_in(selection, key, cx);
                }
                _ => {
                    // The row of a Bar or a Dock: its section is the model's, and the row arrives.
                    self.row_window_follow(config_row_id(
                        &Target::Instance(holder.kind, holder.name.clone()),
                        key,
                    ));
                    let selection =
                        Selection::new(Object::instance(holder.kind, holder.name.clone()))
                            .designated();
                    self.page_arrive(
                        selection.object(),
                        Some(&option_section(holder.kind, key)),
                        key,
                        cx,
                    );
                    self.look_goto(selection, cx);
                }
            },
            // Only the lines of `On desktop` open all of a kind; no row of a page offers it.
            // The modules that keep their own look are the Theme rows' (the mark of an Appearance row),
            // and so are the objects that do not follow the page of the Theme.
            MarkAct::OpenInAll(_)
            | MarkAct::MakeUseModule(_)
            | MarkAct::OpenInModule(_)
            | MarkAct::MakeUseLink(_)
            | MarkAct::OpenInLink(_)
            | MarkAct::MakePopupUse(_)
            | MarkAct::OpenInPopup(_) => {}
        }
    }

    /// A switch of the plan taken out of its row, for the title line of the part it turns on:
    /// the sign of its row (a target with no name: the title says it), its control, and whether it
    /// is on.
    pub(crate) fn opt_title_switch(
        &mut self,
        t: &Tokens,
        ctx: &RowCtx,
        row: &PlanField,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, AnyElement, bool) {
        let field = &row.field;
        let on = field.effective() == Some(&Value::Bool(true));
        let sign = self
            .opt_config_sign(&ctx.target, field)
            .map(|_| self.config_row_target_named(t, &ctx.target, field, String::new(), cx));
        (sign, self.obj_field_control(t, ctx, field, cx), on)
    }

    /// The row of one setting of the plan: the control of the Objects pages and, as its name, the
    /// target of its window.
    pub(crate) fn opt_field_row(
        &mut self,
        t: &Tokens,
        ctx: &RowCtx,
        row: &PlanField,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let field = &row.field;
        // The row does not apply now: it stays where it is, greyed, with what it needs in
        // the place of its hint and its value in the place of its control. Nothing of it acts.
        if let Some(reason) = &field.inactive {
            let value = field
                .effective()
                .map(|value| field.display(value))
                .unwrap_or_default();
            let control = div()
                .id(SharedString::from(format!(
                    "{}-inactive-{}",
                    ctx.id, field.key
                )))
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.small))
                .text_color(t.colors.text_faint)
                .child(SharedString::from(value))
                .into_any_element();
            let mut inactive = Row::new(
                format!("{}-line-{}", ctx.id, field.key),
                loof_settings_model::object_page::page_label(&field.label),
                control,
            )
            .inline(true);
            inactive.muted = true;
            inactive.hint = Some(SharedString::from(reason.clone()));
            return inactive.render(t);
        }
        let control = self.obj_field_control(t, ctx, field, cx);
        // Where the value comes from, what it costs and what the setting is are the window's to say:
        // the name is the target, with the one sign of the row.
        let name = self.config_row_target(t, &ctx.target, field, cx);
        let compact = Row::new(
            format!("{}-line-{}", ctx.id, field.key),
            loof_settings_model::object_page::page_label(&field.label),
            control,
        );
        let at_the_right =
            crate::objects::fields::is_long_segment(field) && ctx.compact && self.is_extended();
        let mut compact = if keeps_its_width(field) || at_the_right {
            compact.inline(true)
        } else if needs_the_width(field) {
            compact
        } else {
            compact
                .in_column()
                .growing(crate::objects::fields::is_slider_field(field))
        };
        compact.name = Some(name);
        compact.arrived = self.page_arrival_of(std::slice::from_ref(&field.key), false);
        // No row of the options tracks the keyboard: the one under the pointer is being set.
        compact.anchoring = Some(crate::carve::anchor::Anchoring {
            id: format!("option-{}", field.key),
            anchor: self.look.anchor.clone(),
            handle: self.scroll_handle("carve-scroll"),
            focused: false,
        });
        compact.warning = field.warning.clone().map(SharedString::from);
        compact.render(t)
    }
}
