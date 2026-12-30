//! A part of the page of an Effect (owner's decision of 6 Dec): its groups fold like the
//! parts of `Appearance` (amendment of 25 Nov). The chevron and the whole title unfold it;
//! a part turned on by a switch (`Docks`, `Bars`, `Popups`) wears it at the end of its title, and
//! stays folded while it is off: there is nothing to set where the Effect does not play.
//!
//! ```text
//! > Launch                                                folded
//! v Docks                                     [ On ]      unfolded, its switch in its title
//!   Applies to                  [ All Docks v ]
//!   Bars                                      [ Off ]     off: no chevron, its place kept
//! ```

use gpui::{AnyElement, Context, FontWeight, IntoElement, SharedString, div, prelude::*, px};
use loof_gpui_kit::focus::activatable_row;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::tokens::Tokens;

use crate::app::Shell;

/// The switch at the end of the title of a part, and whether it is on.
pub(crate) struct PartSwitch {
    /// The sign of the setting the switch writes (a target with no name: the title says it).
    pub mark: Option<AnyElement>,
    pub control: AnyElement,
    pub on: bool,
}

/// The key of a folded part among the open parts of the editor: the parts of an Effect are open
/// until they are folded, so it is the folding that is remembered.
fn folded_key(key: &str) -> String {
    format!("effect-folded:{key}")
}

impl Shell {
    /// The part `key` of the page of an Effect, titled `title`, with `rows` under it while it is
    /// unfolded. `None` when it has nothing to show and no switch.
    pub(crate) fn opt_effect_part(
        &mut self,
        t: &Tokens,
        key: &str,
        title: &str,
        switch: Option<PartSwitch>,
        rows: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.opt_effect_part_with(t, key, title, None, switch, rows, cx)
    }

    /// The same, with `aside` in its title before its switch: what the part plays (the preview of
    /// a part of Weather), seen while it is set; dimmed while the part is off.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn opt_effect_part_with(
        &mut self,
        t: &Tokens,
        key: &str,
        title: &str,
        aside: Option<AnyElement>,
        switch: Option<PartSwitch>,
        rows: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if rows.is_empty() && switch.is_none() {
            return None;
        }
        let c = &t.colors;
        let on = switch.as_ref().is_none_or(|switch| switch.on);
        let foldable = on && !rows.is_empty();
        let open = foldable && !self.look.open_parts.contains(&folded_key(key));
        let toggle = {
            let (entity, key) = (cx.entity(), folded_key(key));
            move |cx: &mut gpui::App| {
                let key = key.clone();
                entity.update(cx, |shell, cx| {
                    if !shell.look.open_parts.remove(&key) {
                        shell.look.open_parts.insert(key);
                    }
                    crate::carve::look::store_open_parts(&shell.look.open_parts);
                    cx.notify();
                });
            }
        };
        let chevron = if foldable {
            icon(
                if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                px(14.),
            )
            .flex_none()
            .text_color(c.text_muted)
            .into_any_element()
        } else {
            div().flex_none().w(px(14.)).into_any_element()
        };
        let head = div()
            .id(SharedString::from(format!("opt-effect-part-{key}")))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_h(px(32.))
            .text_size(px(t.typography.label))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.text_strong)
            .child(chevron)
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .when(!on, |label| label.opacity(0.55))
                    .child(SharedString::from(title.to_owned())),
            );
        let head = if foldable {
            let hovered = c.text;
            activatable_row(
                head.cursor_pointer()
                    .hover(move |style| style.text_color(hovered)),
                t,
                move |_, cx| toggle(cx),
            )
            .into_any_element()
        } else {
            head.into_any_element()
        };
        let (mark, control) = match switch {
            Some(switch) => (switch.mark, Some(switch.control)),
            None => (None, None),
        };
        let line = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_h(px(34.))
            .pt(px(6.))
            .border_b_1()
            .border_color(c.border_subtle)
            .child(head)
            .children(aside.map(|aside| {
                div()
                    .flex_none()
                    .py(px(4.))
                    .when(!on, |aside| aside.opacity(0.45))
                    .child(aside)
            }))
            .children(mark)
            .children(control.map(|control| div().flex_none().child(control)));
        Some(
            div()
                .id(SharedString::from(format!("opt-effect-part-body-{key}")))
                .w_full()
                .flex()
                .flex_col()
                .child(line)
                .when(open, |part| part.children(rows))
                .into_any_element(),
        )
    }
}
