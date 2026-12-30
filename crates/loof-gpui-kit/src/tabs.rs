//! Underlined tabs (`.tabs` of the mockups): document selector, sections of a page,
//! instances of an object type (with their cost chip and a "+" at the end of the row).
//! A single Tab stop; left and right arrows change tab (the focus follows), Home and End
//! go to the ends.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FontWeight, IntoElement, RenderOnce, SharedString, Window, div,
    prelude::*, px,
};

use crate::choice_cards::OnSelect;
use crate::cost::{Cost, CostBadge};
use crate::icons::{Icon, icon};
use crate::interaction::{Axis, ControlState, Look, Looks, event_is_activation, ring, stateful};
use crate::roving;
use crate::tokens::{Tokens, alpha_hsla, tokens, transparent};

/// A tab.
#[derive(Clone, Debug, PartialEq)]
pub struct TabItem {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<Icon>,
    /// Counter displayed after the label ("Themes 12").
    pub count: Option<usize>,
    pub disabled: bool,
    /// Tab containing an error (invalid field): red label and underline.
    pub error: bool,
    /// Cost chip after the label: the tab carries a pending change.
    pub cost: Option<Cost>,
}

impl TabItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            count: None,
            disabled: false,
            error: false,
            cost: None,
        }
    }

    pub fn cost(mut self, cost: Option<Cost>) -> Self {
        self.cost = cost;
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }
}

/// Look of a tab: `border` is the underline color.
pub fn tab_looks(selected: bool, t: &Tokens) -> Looks {
    raw_tab_looks(selected, t).legible(t).focusable(t)
}

fn raw_tab_looks(selected: bool, t: &Tokens) -> Looks {
    let c = &t.colors;
    let (normal, hover) = if selected {
        (
            Look {
                bg: transparent(),
                border: c.primary_400,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: transparent(),
                border: c.primary_400,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
        )
    } else {
        (
            Look {
                bg: transparent(),
                border: transparent(),
                text: c.text_muted,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: transparent(),
                border: alpha_hsla(c.primary_400, 0.42),
                text: c.text,
                ring: None,
                opacity: 1.,
            },
        )
    };
    Looks {
        focus: Look {
            text: c.text_strong,
            ring: Some(ring(c.focus_ring)),
            ..normal.clone()
        },
        disabled: Look {
            opacity: 0.42,
            ..normal.clone()
        },
        error: Look {
            text: c.danger,
            border: c.danger,
            ..normal.clone()
        },
        normal,
        hover,
    }
}

#[derive(IntoElement)]
pub struct Tabs {
    id: ElementId,
    tabs: Vec<TabItem>,
    selected: Option<SharedString>,
    preview: Option<(ControlState, usize)>,
    on_select: Option<OnSelect>,
    /// What follows the tabs, pushed to the right (a "+" button).
    trailing: Option<AnyElement>,
    /// Closer tabs, for a narrow column.
    tight: bool,
}

impl Tabs {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            tabs: Vec::new(),
            selected: None,
            preview: None,
            on_select: None,
            trailing: None,
            tight: false,
        }
    }

    /// Closer tabs, so that a row of five with their counts fits a narrow column.
    pub fn tight(mut self, tight: bool) -> Self {
        self.tight = tight;
        self
    }

    /// An element after the tabs, pushed to the right of the row.
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing = Some(element.into_any_element());
        self
    }

    pub fn tab(mut self, tab: TabItem) -> Self {
        self.tabs.push(tab);
        self
    }

    pub fn tabs(mut self, tabs: impl IntoIterator<Item = TabItem>) -> Self {
        self.tabs.extend(tabs);
        self
    }

    pub fn selected(mut self, id: impl Into<SharedString>) -> Self {
        self.selected = Some(id.into());
        self
    }

    /// Freezes a state on the tab `index`.
    pub fn preview(mut self, state: ControlState, index: usize) -> Self {
        self.preview = Some((state, index));
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Tabs {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let count = self.tabs.len();
        let active = self
            .tabs
            .iter()
            .position(|tab| Some(&tab.id) == self.selected.as_ref());
        let handles = roving::handles((self.id.clone(), "focus"), count, active, window, cx);
        let enabled: Vec<bool> = self.tabs.iter().map(|tab| !tab.disabled).collect();
        let ids: Rc<Vec<SharedString>> =
            Rc::new(self.tabs.iter().map(|tab| tab.id.clone()).collect());
        let mut row = div()
            .id(self.id.clone())
            .flex()
            .items_end()
            .gap(px(if self.tight { 12. } else { 18. }))
            .min_h(px(40.))
            .border_b_1()
            .border_color(t.colors.border_subtle);
        for (index, tab) in self.tabs.iter().enumerate() {
            let selected = active == Some(index);
            let forced = match self.preview {
                Some((state, at)) if at == index => Some(state),
                _ => None,
            };
            let style = tab_looks(selected, &t).style(tab.disabled, tab.error, forced);
            let live = enabled[index] && style.state != ControlState::Disabled;
            let mut item = div()
                .id((self.id.clone(), index.to_string()))
                .track_focus(&handles[index])
                .flex()
                .items_center()
                .gap(px(if self.tight { 4. } else { 7. }))
                .h(px(39.))
                .px(px(1.))
                .mb(px(-1.))
                .border_b_2()
                .text_size(px(t.typography.body))
                .whitespace_nowrap()
                .when(selected, |i| i.font_weight(FontWeight::MEDIUM));
            item = if live {
                item.cursor_pointer()
            } else {
                item.cursor_not_allowed()
            };
            item = stateful(item, &style);
            if live && let Some(handler) = self.on_select.clone() {
                let id = tab.id.clone();
                let key_id = id.clone();
                let key_handler = handler.clone();
                let ids = ids.clone();
                let enabled = enabled.clone();
                let handles = handles.clone();
                item = item
                    .on_click(move |event, window, cx| {
                        // The key down below already activated: ignore GPUI's key-up keyboard click.
                        if !event.is_keyboard() {
                            handler(&id, window, cx);
                        }
                    })
                    .on_key_down(move |event, window, cx| {
                        if event_is_activation(event) {
                            key_handler(&key_id, window, cx);
                            cx.stop_propagation();
                        } else if let Some(target) = roving::navigate(
                            event,
                            Axis::Horizontal,
                            Some(index),
                            &enabled,
                            &handles,
                            window,
                        ) {
                            key_handler(&ids[target], window, cx);
                            cx.stop_propagation();
                        }
                    });
            }
            let glyph = style.base.text;
            row = row.child(
                item.when_some(tab.icon, |i, which| {
                    i.child(icon(which, px(14.)).text_color(glyph))
                })
                .child(tab.label.clone())
                .when_some(tab.count, |i, count| {
                    i.child(
                        div()
                            .text_size(px(t.typography.caption))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_faint)
                            .child(SharedString::from(count.to_string())),
                    )
                })
                .when_some(tab.cost, |i, cost| i.child(CostBadge::new(cost))),
            );
        }
        if let Some(trailing) = self.trailing {
            row = row
                .child(div().flex_1())
                .child(div().flex_none().pb(px(4.)).child(trailing));
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_tab_is_underlined_and_others_are_not() {
        let t = Tokens::fallback();
        let on = tab_looks(true, &t);
        let off = tab_looks(false, &t);
        assert_eq!(on.normal.border, t.colors.primary_400);
        assert_eq!(off.normal.border.a, 0.);
        assert!(off.hover.border.a > 0. && off.hover.border.a < 1.);
        assert_eq!(on.error.border, t.colors.danger);
        assert!(off.focus.ring.is_some());
    }
}
