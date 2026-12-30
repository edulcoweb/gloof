//! `Every value`: the second and last level, an editable table of every key under the
//! selection, with its source.
//!
//! ```text
//! Dock · every key, with its source
//! [ Filter                      ]  [Changed] [Custom]
//! Setting                        Value                From
//! ● Glass highlight                [ slider  82% ]      Daylight copy
//!   dock.background.grain.opacity
//!   Blur radius                  [   0 px      ]      Needs Custom Blur or Custom Glass
//!   dock.background.blur-radius
//! ```
//!
//! The groups, the order and the lines are the model's ([`every_rows_in`]); each Value cell is the
//! control of a Look row, and a write goes the way every write of the face goes (one step of the
//! history, the sentence after it). The table is bounded to the selection it was opened on, and a
//! decision's `More exceptions` narrows it to that decision's exceptions.
//!
//! # Performance
//!
//! The list is a `gpui::list`: only the lines on screen are built. The table is rebuilt when the
//! draft, the selection, the filter or a chip changes, from the tree of the registry that is built
//! once; the list keeps its measured heights and its scroll position while the lines stay the same
//! (a slider dragged in the table), and starts again from the top when they do not (a new filter).

use loof_gpui_kit::ellipsis::Ellipsis;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, ListOffset,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div, list, prelude::*,
    px,
};
use loof_gpui_kit::list_scrollbar::ListScrollbar;
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, tokens};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::carve::Selection;
use loof_settings_model::engine::TreeLevel;
use loof_settings_model::theme_editor::look::{
    DecisionKind, EveryChips, EveryItem, EveryRow, NOTHING_MATCHES, every_rows_at,
    every_rows_of_foundations, level_of,
};
use loof_settings_model::theme_editor::tree::{RootInfo, owned_tree};

use super::Body;
use super::cache::Stamp;
use super::inspector::{action, chip, press, scope_switch_line};
use super::row_view::layout;
use crate::app::Shell;

/// What the table was built from and what it holds.
#[derive(Clone, Debug)]
pub(crate) struct Built {
    stamp: Stamp,
    selection: Selection,
    filter: String,
    chips: EveryChips,
    only: Option<DecisionKind>,
    /// The lines, in order.
    pub items: Rc<Vec<EveryItem>>,
    /// `Dock · every key, with its source`.
    pub title: String,
    pub empty: Option<&'static str>,
    /// What each line is (a key, or a group), to tell whether the list changed shape.
    keys: Vec<String>,
}

/// The width the From column is given.
const FROM: f32 = 76.;

impl Shell {
    /// The `Filter` field, created with the first table.
    pub(crate) fn look_filter_field(&mut self, cx: &mut Context<Self>) -> gpui::Entity<TextInput> {
        if let Some(filter) = self.look.every.filter.clone() {
            return filter;
        }
        let filter = cx.new(|cx| TextInput::new(cx).with_placeholder("Filter"));
        cx.subscribe(
            &filter,
            |this, input, event: &TextInputEvent, cx| match event {
                TextInputEvent::Changed | TextInputEvent::Submitted => cx.notify(),
                TextInputEvent::Cancelled => {
                    // Esc empties the filter; with nothing to empty, it closes the table.
                    if input.read(cx).value().is_empty() {
                        this.look.every.open = None;
                        this.look.every.only = None;
                    } else {
                        input.update(cx, |input, cx| input.set_value("", cx));
                    }
                    cx.notify();
                }
            },
        )
        .detach();
        self.look.every.filter = Some(filter.clone());
        filter
    }

    /// The tree of the registry, built once.
    fn look_every_tree(&mut self) -> Rc<Vec<RootInfo>> {
        let registry = self.settings.registry();
        let of = registry.params().len() + registry.nodes().len();
        if let Some((built_of, tree)) = &self.look.every.tree
            && *built_of == of
        {
            return tree.clone();
        }
        let tree = Rc::new(owned_tree(registry, TreeLevel::Advanced));
        self.look.every.tree = Some((of, tree.clone()));
        tree
    }

    /// The table as the selection, the filter and the chips want it, built if anything changed.
    pub(crate) fn look_every_built(
        &mut self,
        selection: &Selection,
        stamp: &Stamp,
        filter: &str,
    ) -> Built {
        let chips = self.look.every.chips;
        let only = self.look.every.only;
        if let Some(built) = &self.look.every.built
            && built.stamp == *stamp
            && built.selection == *selection
            && built.filter == filter
            && built.chips == chips
            && built.only == only
        {
            return built.clone();
        }
        let tree = self.look_every_tree();
        let scope = self
            .look
            .cache
            .funnel(&self.settings, stamp, selection)
            .every_scope
            .clone();
        let node = scope.as_ref().map(|scope| scope.node.clone());
        let ids: Option<HashSet<String>> = only.map(|kind| {
            let recipe = self.look.cache.recipe(&self.settings, stamp);
            let decision = recipe.decision(kind);
            decision
                .exceptions
                .iter()
                .chain(&decision.more_list)
                .map(|exception| exception.id.clone())
                .collect()
        });
        let input = self.settings.look_input_at(selection);
        // Foundations' `All settings` lists its own keys; the exceptions of a decision
        // and a jump to a setting no object holds read the whole Theme.
        let foundations = selection.is_root() && only.is_none() && self.look.every.flash.is_none();
        let view = if foundations {
            every_rows_of_foundations(&input, &tree, filter, chips)
        } else {
            every_rows_at(
                &input,
                &tree,
                node.as_deref(),
                filter,
                chips,
                level_of(selection, input.layer().map(|facts| facts.kind)).as_ref(),
            )
        };
        let mut items = view.items;
        if let Some(ids) = &ids {
            items = only_rows(items, ids);
        }
        let empty = items.is_empty().then_some(NOTHING_MATCHES);
        let title = match only {
            Some(kind) => format!("{} \u{b7} exceptions", kind.theme_label()),
            // On the Theme page the table says it is the Theme's own keys.
            None if foundations => view.title.clone(),
            // The header already says what the table is about.
            None => String::new(),
        };
        let keys = items
            .iter()
            .map(|item| match item {
                EveryItem::Group(path) => format!("group:{path}"),
                EveryItem::Row(row) => row.row.id.clone(),
            })
            .collect();
        let built = Built {
            stamp: stamp.clone(),
            selection: selection.clone(),
            filter: filter.to_owned(),
            chips,
            only,
            items: Rc::new(items),
            title,
            empty,
            keys,
        };
        // The list starts again when the lines are not the same ones; it keeps its place when only
        // the values changed.
        let same_shape = self
            .look
            .every
            .built
            .as_ref()
            .is_some_and(|old| old.keys == built.keys);
        if !same_shape {
            self.look.every.list.reset(built.items.len());
        }
        // A jump brings its line into view once, when the table first holds it.
        if let Some(flash) = self.look.every.flash.as_mut().filter(|flash| flash.reveal)
            && let Some(index) = built.keys.iter().position(|key| *key == flash.key)
        {
            flash.reveal = false;
            self.look.every.list.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
        }
        self.look.every.built = Some(built.clone());
        built
    }

    /// The tag `Custom`, next to a free value.
    fn look_tag(t: &Tokens, text: &str) -> AnyElement {
        div()
            .flex_none()
            .px(px(5.))
            .rounded_full()
            .border_1()
            .border_color(t.colors.border)
            .text_size(px(t.typography.caption))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.text_muted)
            .child(SharedString::from(text.to_owned()))
            .into_any_element()
    }

    /// A line of the table.
    fn look_every_row(
        &mut self,
        line: &EveryRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let c = t.colors;
        let row = &line.row;
        let group = SharedString::from(format!("look-every-line-{}", row.id));
        // The name is the target of the window of the row, with its one sign.
        let keys = self.look_row_keys(row);
        let name = div()
            .flex()
            .items_center()
            .min_w_0()
            .child(self.look_row_target(&t, row, &keys, cx));
        // The key in mono; `Custom` goes before it.
        let under = {
            let key = row.key.clone();
            let copy = {
                let key = key.clone();
                cx.listener(move |shell, _, _, cx| shell.look_copy_key(&key, cx))
            };
            let copy_key = {
                let key = key.clone();
                cx.listener(move |shell, event: &KeyDownEvent, _, cx| {
                    if loof_gpui_kit::interaction::event_is_activation(event) {
                        shell.look_copy_key(&key, cx);
                        cx.stop_propagation();
                    }
                })
            };
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .min_w_0()
                .children(line.custom.then(|| Self::look_tag(&t, "Custom")))
                .child(
                    div()
                        .id(SharedString::from(format!("look-every-key-{}", row.id)))
                        .flex_1()
                        .min_w_0()
                        .ellipsis()
                        .cursor_pointer()
                        .tab_index(0)
                        .font_family(t.typography.mono.clone())
                        .text_size(px(t.typography.micro))
                        .text_color(c.text_faint)
                        .opacity(0.6)
                        .group_hover(group.clone(), move |style| {
                            style.opacity(1.).text_color(c.text_muted)
                        })
                        .hover(move |style| style.text_color(c.text_strong))
                        .tooltip(tooltip_text("Copy the key"))
                        .on_click(copy)
                        .on_key_down(copy_key)
                        .child(SharedString::from(key)),
                )
                .into_any_element()
        };
        let label = div()
            .flex_1()
            .min_w_0()
            .when(row.tiers.is_some(), |label| {
                label.min_w(px(super::tiers_view::LABEL_MIN))
            })
            .flex()
            .flex_col()
            .child(name)
            .child(under);
        let from = div()
            .flex_none()
            .w(px(FROM))
            .text_size(px(t.typography.caption))
            .line_height(gpui::relative(1.25))
            .text_color(c.text_muted)
            .child(SharedString::from(line.from.clone()));
        let head = div()
            .flex()
            .items_center()
            .gap(px(layout::GAP))
            .min_h(px(layout::MIN_HEIGHT - 8.))
            .py(px(3.))
            .child(label);
        // A row of this table is one key: its own control, the segments of a step with the slider
        // under them (the key of a block is a member's, whatever the page).
        // A set lays its chips under the label, across the row.
        let column = if super::row_view::is_set(row) {
            let control = self.look_control_filling(row, None, window, cx);
            div()
                .flex()
                .flex_col()
                .child(head.child(from))
                .child(super::row_view::chips_line(control).pb(px(t.spacing.sm)))
        } else {
            let control = self.look_row_control(row, false, None, None, window, cx);
            div().flex().flex_col().child(
                head.child(control.cell_at_least(layout::CONTROL))
                    .child(from),
            )
        };
        // The line a jump came for is marked for a moment.
        let flashing = self
            .look
            .every
            .flash
            .as_ref()
            .is_some_and(|flash| flash.key == row.id || flash.key == row.key);
        column
            .id(SharedString::from(format!("look-every-{}", row.id)))
            .group(group)
            .w_full()
            .border_b_1()
            .border_color(c.border_subtle)
            .when(flashing, |line| line.bg(alpha_hsla(c.primary_500, 0.18)))
            .into_any_element()
    }

    /// An item of the list: the title of a group, or a line.
    fn look_every_item(
        &mut self,
        item: &EveryItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        match item {
            EveryItem::Group(path) => div()
                .pt(px(10.))
                .pb(px(4.))
                .text_size(px(t.typography.small))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_muted)
                .child(SharedString::from(path.clone()))
                .into_any_element(),
            EveryItem::Row(line) => self.look_every_row(line, window, cx),
        }
    }
}

/// The lines of `ids` alone, with the titles of the groups that still hold one.
fn only_rows(items: Vec<EveryItem>, ids: &HashSet<String>) -> Vec<EveryItem> {
    let mut out: Vec<EveryItem> = Vec::new();
    let mut group: Option<EveryItem> = None;
    for item in items {
        match item {
            EveryItem::Group(_) => group = Some(item),
            EveryItem::Row(ref line) if ids.contains(&line.row.id) => {
                out.extend(group.take());
                out.push(item);
            }
            EveryItem::Row(_) => {}
        }
    }
    out
}

/// `Every value` of the selection, as the body of the window.
pub(super) fn render(
    shell: &mut Shell,
    selection: &Selection,
    stamp: &Stamp,
    cx: &mut Context<Shell>,
) -> Body {
    let t = tokens(cx);
    let c = t.colors;
    let filter = shell.look_filter_field(cx);
    let text = filter.read(cx).value().to_owned();
    let built = shell.look_every_built(selection, stamp, &text);
    let bands = shell.look_bands(&t, stamp, cx);
    // The exceptions of a decision stand over the root, which has no `Essential · All`.
    let back = shell.look.every.only.is_some().then(|| {
        div().flex().pb(px(8.)).child(press(
            action("look-every-back", "Back to Theme", &t),
            &t,
            cx,
            |shell, _, cx| shell.look_set_all(false, cx),
        ))
    });
    // An object has it in its fixed line; the root has none, and the exceptions of a decision have
    // their way back instead.
    let switch =
        (shell.look.every.only.is_none() && shell.carve.selection().is_root()).then(|| {
            let switch = shell.look_scope_switch(cx);
            scope_switch_line(switch)
        });

    let chips = shell.look.every.chips;
    let toggles = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(div().flex_1().min_w_0().child(filter))
        .child(
            chip("look-every-changed", "Changed", chips.changed, &t).on_click(cx.listener(
                |shell, _, _, cx| {
                    shell.look.every.chips.changed = !shell.look.every.chips.changed;
                    cx.notify();
                },
            )),
        )
        .child(
            chip("look-every-custom", "Custom", chips.custom, &t).on_click(cx.listener(
                |shell, _, _, cx| {
                    shell.look.every.chips.custom = !shell.look.every.chips.custom;
                    cx.notify();
                },
            )),
        );
    let column_head = div()
        .flex()
        .items_center()
        .gap(px(layout::GAP))
        .pr(px(12.))
        .pt(px(6.))
        .pb(px(4.))
        .border_b_1()
        .border_color(c.border)
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.text_muted)
        .child(div().w(px(layout::MARK)))
        .child(div().flex_1().min_w_0().child("Setting"))
        .child(div().flex_none().w(px(layout::CONTROL)).child("Value"))
        .child(div().flex_none().w(px(FROM)).child("From"));

    let body = if let Some(empty) = built.empty {
        div()
            .py(px(16.))
            .text_size(px(t.typography.small))
            .text_color(c.text_muted)
            .child(empty)
            .into_any_element()
    } else {
        let items = built.items.clone();
        let state = shell.look.every.list.clone();
        let rows = list(
            state.clone(),
            cx.processor(move |this, ix: usize, window, cx| match items.get(ix) {
                Some(item) => this.look_every_item(item, window, cx),
                None => div().into_any_element(),
            }),
        )
        .size_full();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .pr(px(12.))
            .child(rows)
            .child(ListScrollbar::new("look-every-scrollbar", state))
            .into_any_element()
    };

    let page = div()
        .id("look-every")
        .size_full()
        .flex()
        .flex_col()
        .px(px(t.spacing.page_padding))
        .pt(px(t.spacing.md))
        .children(back)
        .children(bands)
        .when(!built.title.is_empty(), |page| {
            page.child(
                div()
                    .pb(px(6.))
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .child(SharedString::from(built.title.clone())),
            )
        })
        .children(switch)
        .child(toggles)
        .child(column_head)
        .child(body);
    Body::Fill(page.into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_settings_model::engine::Values;
    use loof_settings_model::theme_editor::look::{LookInput, every_rows_in};

    fn rows_of(model: &loof_settings_model::SettingsModel, node: &str) -> Vec<EveryItem> {
        let registry = model.registry();
        let (draft, saved) = (Values::new(), Values::new());
        let input = LookInput::new(registry, &draft, &saved);
        let tree = owned_tree(registry, TreeLevel::Advanced);
        every_rows_in(&input, &tree, Some(node), "", EveryChips::default()).items
    }

    fn model() -> loof_settings_model::SettingsModel {
        let mut model = loof_settings_model::SettingsModel::new();
        let demo = crate::offline::demo_snapshot();
        model
            .adopt_snapshot(&loof_settings_model::Snapshot {
                revision: demo.revision,
                config: demo.config,
                registry: demo.registry,
                appearance: demo.appearance,
                effects: demo.effects,
            })
            .expect("the demo snapshot is valid");
        model
    }

    #[test]
    fn the_exceptions_of_a_decision_leave_their_lines_and_the_titles_that_still_hold_one() {
        let model = model();
        let items = rows_of(&model, "dock");
        let all = items
            .iter()
            .filter(|item| matches!(item, EveryItem::Row(_)))
            .count();
        assert!(all > 8, "the Dock has many keys");
        let kept: HashSet<String> = ["dock.background.grain.opacity".to_owned()].into();
        let only = only_rows(items, &kept);
        let rows: Vec<&str> = only
            .iter()
            .filter_map(|item| match item {
                EveryItem::Row(line) => Some(line.row.id.as_str()),
                EveryItem::Group(_) => None,
            })
            .collect();
        assert_eq!(rows, ["dock.background.grain.opacity"]);
        assert!(
            matches!(only.first(), Some(EveryItem::Group(_))),
            "its group title comes with it"
        );
        assert_eq!(only.len(), 2, "no other title is kept");
        assert!(only_rows(rows_of(&model, "dock"), &HashSet::new()).is_empty());
    }
}
