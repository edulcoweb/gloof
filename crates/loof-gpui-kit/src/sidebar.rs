//! Sidebar elements: navigation entry with cost chip, group label, object sub-entry,
//! and the 184 px container (mockups: `.nav`, `.nav-label`, `.child`).
//! Enter and Space activate the focused element; Tab walks through them in display order.

use crate::ellipsis::Ellipsis;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FontWeight, IntoElement, ParentElement, RenderOnce, SharedString,
    StyleRefinement, Styled, Window, div, prelude::*, px,
};

use crate::button::Handler;
use crate::cost::{Cost, CostBadge};
use crate::icons::{Icon, icon};
use crate::interaction::{ControlState, Look, Looks, event_is_activation, ring, stateful};
use crate::scroll_area::ScrollArea;
use crate::tokens::{Tokens, alpha_hsla, tokens, transparent};

/// Look of an entry depending on whether it is the current page or not.
pub fn nav_looks(selected: bool, t: &Tokens) -> Looks {
    raw_nav_looks(selected, t).legible(t).focusable(t)
}

fn raw_nav_looks(selected: bool, t: &Tokens) -> Looks {
    let c = &t.colors;
    let normal = if selected {
        Look {
            bg: c.control_bg_selected,
            border: c.control_border_selected,
            text: c.text_strong,
            ring: None,
            opacity: 1.,
        }
    } else {
        Look {
            bg: transparent(),
            border: transparent(),
            text: c.text_muted,
            ring: None,
            opacity: 1.,
        }
    };
    Looks {
        hover: if selected {
            normal.clone()
        } else {
            Look {
                bg: c.raised,
                text: c.text,
                ..normal.clone()
            }
        },
        focus: Look {
            border: c.primary_600,
            ring: Some(ring(c.focus_ring)),
            text: c.text_strong,
            ..normal.clone()
        },
        disabled: Look {
            opacity: 0.42,
            ..normal.clone()
        },
        error: Look {
            border: c.danger,
            ..normal.clone()
        },
        normal,
    }
}

/// Navigation entry: icon, label, cost chip or "Soon" marker.
#[derive(IntoElement)]
pub struct SidebarItem {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    selected: bool,
    cost: Option<Cost>,
    /// "Soon" marker: the object does not exist yet, its page is only an announcement.
    soon: bool,
    disabled: bool,
    /// Folded sidebar: the icon alone, the label in a tooltip, the chip in a corner.
    compact: bool,
    preview: Option<ControlState>,
    on_click: Option<Handler>,
}

impl SidebarItem {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            selected: false,
            cost: None,
            soon: false,
            disabled: false,
            compact: false,
            preview: None,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Draft chip: the cost of the change pending in this section.
    pub fn cost(mut self, cost: Cost) -> Self {
        self.cost = Some(cost);
        self
    }

    /// "Soon" marker at the end of the entry.
    pub fn soon(mut self, soon: bool) -> Self {
        self.soon = soon;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The entry of a folded sidebar ([`Sidebar::compact`]).
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub fn preview(mut self, state: ControlState) -> Self {
        self.preview = Some(state);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// The tooltip label of a folded entry: "Soon" is added to it, as is the pending cost.
fn compact_tooltip(label: &str, soon: bool, cost: Option<Cost>) -> SharedString {
    match (cost, soon) {
        (Some(cost), _) => format!("{label} · {}", cost.label()).into(),
        (None, true) => format!("{label} · Soon").into(),
        (None, false) => SharedString::from(label.to_owned()),
    }
}

impl RenderOnce for SidebarItem {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let style = nav_looks(self.selected, &t).style(self.disabled, false, self.preview);
        let disabled = style.state == ControlState::Disabled;
        let glyph = if self.selected {
            t.colors.accent_text
        } else {
            style.base.text
        };
        let mut item = div()
            .id(self.id)
            .flex()
            .items_center()
            .w_full()
            .border_1()
            .rounded(px(t.radii.md))
            .text_size(px(t.typography.base))
            .whitespace_nowrap();
        item = if self.compact {
            item.relative()
                .justify_center()
                .min_h(px(38.))
                .tooltip(crate::tooltip::tooltip_text(compact_tooltip(
                    &self.label,
                    self.soon,
                    self.cost,
                )))
        } else {
            item.gap(px(9.)).min_h(px(34.)).px(px(10.))
        };
        item = if disabled {
            item.cursor_not_allowed()
        } else {
            item.cursor_pointer().tab_index(0)
        };
        item = stateful(item, &style);
        if let Some(handler) = self.on_click.filter(|_| !disabled) {
            let key = handler.clone();
            item = item
                .on_click(move |event, window, cx| {
                    // The key down below already activated: ignore GPUI's key-up keyboard click.
                    if !event.is_keyboard() {
                        handler(window, cx);
                    }
                })
                .on_key_down(move |event, window, cx| {
                    if event_is_activation(event) {
                        key(window, cx);
                        cx.stop_propagation();
                    }
                });
        }
        item = item.when_some(self.icon, |i, which| {
            i.child(icon(which, px(19.)).text_color(glyph))
        });
        if self.compact {
            // Folded: without an icon, the initial holds its place; the pending cost becomes a dot
            // in the corner, in the color of its chip.
            let initial = self.icon.is_none().then(|| {
                SharedString::from(
                    self.label
                        .chars()
                        .next()
                        .map(String::from)
                        .unwrap_or_default(),
                )
            });
            return item
                .children(initial)
                .when_some(self.cost, |i, cost| {
                    i.child(
                        div()
                            .absolute()
                            .top(px(5.))
                            .right(px(5.))
                            .size(px(7.))
                            .rounded_full()
                            .border_1()
                            .border_color(t.colors.sidebar_bg)
                            .bg(cost.color(&t)),
                    )
                })
                .into_any_element();
        }
        item.child(div().flex_1().min_w_0().ellipsis().child(self.label))
            .child(match entry_end(self.cost, self.soon) {
                EntryEnd::Cost(cost) => CostBadge::new(cost).small().into_any_element(),
                EntryEnd::Soon => div()
                    .flex_none()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(t.radii.pill))
                    .bg(alpha_hsla(t.colors.primary_500, 0.16))
                    .text_size(px(t.typography.micro))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.accent_text)
                    .child("SOON")
                    .into_any_element(),
                EntryEnd::Nothing => div().into_any_element(),
            })
            .into_any_element()
    }
}

/// What closes an entry. The current page says so by its tone alone: an orchid dot would also be
/// the update dot (a state is never orchid), so the end of an entry carries a pending cost,
/// the "Soon" marker, or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryEnd {
    Cost(Cost),
    Soon,
    Nothing,
}

fn entry_end(cost: Option<Cost>, soon: bool) -> EntryEnd {
    match (cost, soon) {
        (Some(cost), _) => EntryEnd::Cost(cost),
        (None, true) => EntryEnd::Soon,
        (None, false) => EntryEnd::Nothing,
    }
}

/// Group label of the sidebar ("OBJECTS").
#[derive(IntoElement)]
pub struct SidebarLabel {
    text: SharedString,
    compact: bool,
}

impl SidebarLabel {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            compact: false,
        }
    }

    /// Folded sidebar: a hairline separates the groups in place of their name.
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }
}

impl RenderOnce for SidebarLabel {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        if self.compact {
            return div()
                .mt(px(12.))
                .mb(px(7.))
                .mx(px(8.))
                .h(px(1.))
                .bg(t.colors.border_subtle)
                .into_any_element();
        }
        div()
            .mt(px(17.))
            .mb(px(2.))
            .mx(px(10.))
            .text_size(px(t.typography.micro))
            .font_weight(FontWeight::BOLD)
            .text_color(t.colors.text_subtle)
            .child(SharedString::from(self.text.to_uppercase()))
            .into_any_element()
    }
}

/// Sub-entry of an object (Dock instance, Status bar…): dot, name, detail on the right.
#[derive(IntoElement)]
pub struct SidebarChild {
    id: ElementId,
    label: SharedString,
    detail: Option<SharedString>,
    selected: bool,
    cost: Option<Cost>,
    preview: Option<ControlState>,
    on_click: Option<Handler>,
}

impl SidebarChild {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            detail: None,
            selected: false,
            cost: None,
            preview: None,
            on_click: None,
        }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn cost(mut self, cost: Cost) -> Self {
        self.cost = Some(cost);
        self
    }

    pub fn preview(mut self, state: ControlState) -> Self {
        self.preview = Some(state);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for SidebarChild {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let c = &t.colors;
        // Same tonal contract as the entry, frameless at rest.
        let mut looks = nav_looks(self.selected, &t);
        looks.normal.border = transparent();
        looks.hover.border = transparent();
        let style = looks.style(false, false, self.preview);
        let mut child = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(7.))
            .w_full()
            .min_h(px(32.))
            .px(px(7.))
            .py(px(4.))
            .border_1()
            .rounded(px(7.))
            .cursor_pointer()
            .tab_index(0);
        child = stateful(child, &style);
        if let Some(handler) = self.on_click {
            let key = handler.clone();
            child = child
                .on_click(move |event, window, cx| {
                    // The key down below already activated: ignore GPUI's key-up keyboard click.
                    if !event.is_keyboard() {
                        handler(window, cx);
                    }
                })
                .on_key_down(move |event, window, cx| {
                    if event_is_activation(event) {
                        key(window, cx);
                        cx.stop_propagation();
                    }
                });
        }
        child
            .child(
                div()
                    .flex_none()
                    .size(px(4.))
                    .rounded_full()
                    .bg(if self.selected {
                        c.primary_400
                    } else {
                        c.text_faint
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.caption))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.label),
            )
            .when_some(self.detail, |row, detail| {
                row.child(
                    div()
                        .text_size(px(t.typography.micro))
                        .text_color(c.text_faint)
                        .child(detail),
                )
            })
            .when_some(self.cost, |row, cost| {
                row.child(CostBadge::new(cost).small())
            })
    }
}

/// Indented list of sub-entries, with a guide hairline on the left (`.nav-children`).
#[derive(IntoElement)]
pub struct SidebarChildren {
    children: Vec<AnyElement>,
}

impl SidebarChildren {
    pub fn new() -> Self {
        Self {
            children: Vec::new(),
        }
    }
}

impl Default for SidebarChildren {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for SidebarChildren {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for SidebarChildren {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .mt(px(1.))
            .mb(px(3.))
            .ml(px(31.))
            .pl(px(8.))
            .border_l_1()
            .border_color(t.colors.border_subtle)
            .children(self.children)
    }
}

/// Sidebar container: 184 px, tinted background, hairline on the right; folded, a column of 64 px
/// icons.
#[derive(IntoElement)]
pub struct Sidebar {
    style: StyleRefinement,
    compact: bool,
    width: Option<f32>,
    children: Vec<AnyElement>,
    foot: Option<AnyElement>,
}

impl Sidebar {
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            compact: false,
            width: None,
            children: Vec::new(),
            foot: None,
        }
    }

    /// A band that closes the column, edge to edge: it ignores the padding of the entries, so its
    /// rule can span the whole width and sit on the same line as the foot of the page.
    pub fn foot(mut self, foot: impl IntoElement) -> Self {
        self.foot = Some(foot.into_any_element());
        self
    }

    /// The unfolded width, in logical pixels, when the application lets the user choose it (a column
    /// whose edge drags); `spacing.sidebar_width` otherwise. Folded, the column keeps its own.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Folded: the width of `spacing.sidebar_width_compact`. Entries and labels each take their own
    /// `compact`.
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }
}

impl Default for Sidebar {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for Sidebar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Sidebar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Sidebar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let mut root = div();
        *root.style() = self.style;
        let has_foot = self.foot.is_some();
        root.flex()
            .flex_col()
            .flex_none()
            .w(px(if self.compact {
                t.spacing.sidebar_width_compact
            } else {
                self.width.unwrap_or(t.spacing.sidebar_width)
            }))
            .border_r_1()
            .border_color(t.colors.border_subtle)
            .bg(t.colors.sidebar_bg)
            // The entries scroll in a window too short for them, and never run under the foot. Their
            // own column is at least as tall as the room, so what is set apart stays at its bottom.
            .child(
                ScrollArea::new("sidebar-entries")
                    .unfocusable()
                    .column()
                    .end_space(0.)
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow()
                            .flex_shrink_0()
                            .pt(px(20.))
                            .px(px(if self.compact { 10. } else { 13. }))
                            .pb(px(if has_foot { 0. } else { 14. }))
                            .gap(px(1.))
                            .children(self.children),
                    ),
            )
            .children(self.foot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_entry_uses_the_selected_tone_and_is_not_re_highlighted_on_hover() {
        let t = Tokens::fallback();
        let on = nav_looks(true, &t);
        let off = nav_looks(false, &t);
        assert_eq!(on.normal.bg, t.colors.control_bg_selected);
        assert_eq!(on.hover, on.normal);
        assert_eq!(off.normal.bg.a, 0.);
        assert_eq!(off.hover.bg, t.colors.raised);
        assert!(off.focus.ring.is_some());
    }

    #[test]
    fn the_end_of_an_entry_is_a_cost_the_soon_marker_or_nothing_never_a_dot() {
        assert_eq!(entry_end(None, false), EntryEnd::Nothing);
        assert_eq!(entry_end(None, true), EntryEnd::Soon);
        assert_eq!(
            entry_end(Some(Cost::Restart), false),
            EntryEnd::Cost(Cost::Restart)
        );
        // A cost wins over the "Soon" marker.
        assert_eq!(
            entry_end(Some(Cost::Live), true),
            EntryEnd::Cost(Cost::Live)
        );
    }

    #[test]
    fn a_compact_entry_names_its_page_and_pending_cost_in_its_tooltip() {
        assert_eq!(compact_tooltip("Docks", false, None).as_ref(), "Docks");
        assert_eq!(
            compact_tooltip("Island", true, None).as_ref(),
            "Island · Soon"
        );
        assert_eq!(
            compact_tooltip("Theme", false, Some(Cost::Live)).as_ref(),
            "Theme · Live preview"
        );
    }
}
