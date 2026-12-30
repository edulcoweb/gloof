//! The window of a row: one generic window that says everything a row of Settings has to say,
//! made of **blocks, one per subject**, each with its sentence, the values in play and the actions
//! that concern that subject and no other.
//!
//! ```text
//! Shadow ◂ the target: the name, and one sign when the row has something to say
//!
//! ┌──────────────────────────────────────────────┐
//! │ Shadow                  Popups › All popups  │  [⊞] [×]   the header (the buttons when pinned)
//! │ The shadow under a popup.                    │
//! │ ──────────────────────────────────────────── │
//! │ [tree] Panel has its own value for this …    │  a block: the sign of its state, its sentence,
//! │        All popups   Soft                     │  a light table (or `Deep → Soft`), its actions
//! │        Panel        None                     │
//! │        ↶ Make Panel use this value           │
//! │        ↗ Open in Panel                       │
//! │ ──────────────────────────────────────────── │
//! │ [disk] Changed since the last save.          │
//! │        Deep → Soft                           │
//! │        ↶ Undo                                │
//! └──────────────────────────────────────────────┘
//! ```
//!
//! - [`RowTarget`] is what the row shows: its name and, when it has a sign ([`RowSign`], the
//!   strongest of its states), that one icon. Name and icon are one focusable target: hovering,
//!   clicking or Enter on either is the same gesture. A row with no sign is the name alone, still a
//!   target.
//! - [`RowWindowContent`] is the content, the same in both forms. [`floating_frame`] dresses it as a
//!   popup (`overlay`, a border, the popover shadow, a height of its own, scrolling when the blocks
//!   are many) and [`pane_frame`] as the pane at the right of a page.
//! - There is no button in it: an action is a verb with an icon, in the colours of a link
//!   ([`crate::link::colors`]), the names of the objects in bold, one per line, without an underline
//!   (it is a word that acts in a row). No label ends with `…`.
//!
//! The kit knows nothing of the Settings model: it has its own plain data ([`WindowBlock`],
//! [`WindowAction`]…) and the application maps its words to it.
//! Where the window is, when it opens and what the actions do is the application's: the kit draws.
//!
//! # Cost
//!
//! A row at rest costs one [`RowTarget`] with at most one icon. The content is only built by the
//! caller when a window is open, and nothing is computed per frame for a closed one.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FontWeight, HighlightStyle, Hsla, IntoElement, ParentElement,
    RenderOnce, SharedString, Stateful, StatefulInteractiveElement, Styled, StyledText, Window,
    div, prelude::*, px, transparent_black,
};

use crate::focus::activatable_row;
use crate::icons::{Icon, icon};
use crate::scroll_area::ScrollArea;
use crate::tokens::{Tokens, tokens};
use crate::tooltip::tooltip_text;

/// The width of the window, in both forms, in px.
pub const WIDTH: f32 = 320.;
/// The height of the floating form, past which its content scrolls, in px.
pub const MAX_HEIGHT: f32 = 560.;
/// The height of a target: a row's name and its sign, in px.
pub const TARGET_HEIGHT: f32 = 28.;
/// The side of a header button, in px.
pub const HEADER_BUTTON: f32 = 24.;
/// The size of a state icon on a row and in a block, and of an action's icon, in px.
pub const SIGN: f32 = 13.;
/// The least height of an action: a line to aim at, in px.
const ACTION_HEIGHT: f32 = 24.;
/// The room between a block and what is above it, and between its rule and its sentence, in px.
const BLOCK_GAP: f32 = 10.;
/// The gap between an icon and its label (an action), and between the sentence and what follows it.
const ICON_GAP: f32 = 6.;

/// What an action or a button runs.
pub type OnAct = Rc<dyn Fn(&mut Window, &mut App)>;
/// What a target does when the pointer comes on it (`true`) or leaves it (`false`).
pub type OnHover = Rc<dyn Fn(bool, &mut Window, &mut App)>;

// -- The sign ---------------------------------------------------------------------------------

/// What a row says of itself, from the strongest to the weakest: the first the row has is its one
/// sign.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowSign {
    /// A more precise one keeps its own value (the tree, in `warn`).
    Kept,
    /// The value is set here (the child apart, in `info`).
    Own,
    /// The value no longer follows the setting it would follow (the open link).
    Unlinked,
    /// The value follows another setting (the link).
    Linked,
    /// The value changed since the last save (the floppy disk).
    Unsaved,
}

impl RowSign {
    /// The glyph of the state.
    pub fn icon(self) -> Icon {
        match self {
            Self::Kept => Icon::Kept,
            Self::Own => Icon::Own,
            Self::Unlinked => Icon::Unlink,
            Self::Linked => Icon::Link,
            Self::Unsaved => Icon::Unsaved,
        }
    }

    /// Its colour: what is worth a look is `warn`, what is good to know `info`, the rest is the grey
    /// of the text that tells.
    pub fn tint(self, t: &Tokens) -> Hsla {
        match self {
            Self::Kept => t.colors.warn,
            Self::Own => t.colors.info,
            Self::Unlinked | Self::Linked | Self::Unsaved => t.colors.text_muted,
        }
    }

    /// What a screen reader says of the sign.
    pub fn label(self) -> &'static str {
        match self {
            Self::Kept => "Another one has its own value",
            Self::Own => "Has its own value",
            Self::Unlinked => "No longer follows another setting",
            Self::Linked => "Follows another setting",
            Self::Unsaved => "Changed since the last save",
        }
    }

    /// The sign alone, [`SIGN`] px, tinted. An icon does not take the colour of its parent.
    pub fn render(self, t: &Tokens) -> gpui::Svg {
        icon(self.icon(), px(SIGN)).text_color(self.tint(t))
    }
}

// -- Words ------------------------------------------------------------------------------------

/// A sentence or an action's label: runs of words, the names of the objects marked (`main_dock`,
/// `All popups`): they are drawn in bold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rich {
    runs: Vec<(SharedString, bool)>,
}

impl Rich {
    pub fn new() -> Self {
        Self::default()
    }

    /// Plain words only.
    pub fn plain(text: impl Into<SharedString>) -> Self {
        Self::new().text(text)
    }

    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.runs.push((text.into(), false));
        self
    }

    /// The name of an object, in bold.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.runs.push((name.into(), true));
        self
    }

    /// The words without their emphasis.
    pub fn to_text(&self) -> String {
        self.runs.iter().map(|(text, _)| text.as_ref()).collect()
    }

    /// The byte ranges of the names in [`Rich::to_text`].
    pub fn name_ranges(&self) -> Vec<Range<usize>> {
        let mut at = 0;
        let mut ranges = Vec::new();
        for (text, strong) in &self.runs {
            let end = at + text.len();
            if *strong && !text.is_empty() {
                ranges.push(at..end);
            }
            at = end;
        }
        ranges
    }

    /// The words as text, the names in `weight` and, when given, in `color`; the rest inherits.
    fn styled(&self, weight: FontWeight, color: Option<Hsla>) -> StyledText {
        let style = HighlightStyle {
            font_weight: Some(weight),
            color,
            ..Default::default()
        };
        StyledText::new(SharedString::from(self.to_text()))
            .with_highlights(self.name_ranges().into_iter().map(|range| (range, style)))
    }
}

// -- The data ---------------------------------------------------------------------------------

/// One line of a comparison between objects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowRow {
    pub label: SharedString,
    pub value: SharedString,
    /// The level the page writes: drawn in full where the others are muted.
    pub current: bool,
}

/// What a block shows of the values in play.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowValues {
    None,
    /// The objects side by side: a light table.
    Table(Vec<WindowRow>),
    /// A chronological change, on one line: `was → now`.
    Change {
        was: SharedString,
        now: SharedString,
    },
}

/// A verb with an icon, in the colours of a link.
#[derive(Clone)]
pub struct WindowAction {
    pub label: Rich,
    pub icon: Icon,
    /// What the action changes besides the row, under it, in one sentence.
    pub consequence: Option<SharedString>,
    pub on_click: OnAct,
}

impl WindowAction {
    pub fn new(
        label: Rich,
        icon: Icon,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label,
            icon,
            consequence: None,
            on_click: Rc::new(on_click),
        }
    }

    pub fn consequence(mut self, sentence: impl Into<SharedString>) -> Self {
        self.consequence = Some(sentence.into());
        self
    }
}

/// One subject of the window.
#[derive(Clone)]
pub struct WindowBlock {
    /// The state it explains; none for a block that only says where the value comes from: its
    /// gutter stays empty.
    pub sign: Option<RowSign>,
    pub says: Rich,
    pub values: WindowValues,
    pub actions: Vec<WindowAction>,
}

/// The form the window is in: the pane of the page, or a floating window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowForm {
    Pane,
    Floating,
}

/// The buttons of the header, which a window that is only previewed does not show.
#[derive(Clone)]
pub struct HeaderButtons {
    /// Passes to the other form; none where there is only one (the compact window).
    pub toggle: Option<(WindowForm, OnAct)>,
    pub on_close: OnAct,
}

// -- The target -------------------------------------------------------------------------------

/// The target of a row: its name and, when it has a sign, that one icon, 8 px after it. It is a
/// Tab stop; a click, Enter or Space is `on_activate`. Children are drawn inside it, as the
/// floating window is (an anchored child).
#[derive(IntoElement)]
pub struct RowTarget {
    id: ElementId,
    name: SharedString,
    sign: Option<RowSign>,
    open: bool,
    on_activate: OnAct,
    on_hover: Option<OnHover>,
    on_escape: Option<OnAct>,
    children: Vec<AnyElement>,
}

impl RowTarget {
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        sign: Option<RowSign>,
        on_activate: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            sign,
            open: false,
            on_activate: Rc::new(on_activate),
            on_hover: None,
            on_escape: None,
            children: Vec::new(),
        }
    }

    /// Its window is open and pinned: the target stays lit.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// The pointer came on the target or left it.
    pub fn on_hover(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }

    /// Escape, with the focus on the target.
    pub fn on_escape(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_escape = Some(Rc::new(handler));
        self
    }

    /// What a screen reader says of the target: the name and the state's label.
    pub fn accessible_label(&self) -> String {
        match self.sign {
            Some(sign) => format!("{}: {}", self.name, sign.label()),
            None => self.name.to_string(),
        }
    }
}

impl ParentElement for RowTarget {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for RowTarget {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let c = t.colors;
        let raised = c.raised;
        let on_activate = self.on_activate.clone();
        // The border is part of the 28 px: 7 px of padding and the line make the 8 px of the design.
        let mut target = div()
            .id(self.id)
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(t.spacing.md))
            .h(px(TARGET_HEIGHT))
            .px(px(t.spacing.md - 1.))
            .border_1()
            .border_color(if self.open {
                c.border
            } else {
                transparent_black()
            })
            .rounded(px(t.radii.control))
            .when(self.open, |target| target.bg(raised))
            .hover(move |style| style.bg(raised))
            .text_size(px(t.typography.base))
            .text_color(c.text_strong)
            .child(div().min_w_0().child(self.name))
            .children(self.sign.map(|sign| sign.render(&t)));
        if let Some(on_hover) = self.on_hover {
            target = target.on_hover(move |hovered, window, cx| on_hover(*hovered, window, cx));
        }
        if let Some(on_escape) = self.on_escape {
            target = target.on_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    on_escape(window, cx);
                    cx.stop_propagation();
                }
            });
        }
        activatable_row(target, &t, move |window, cx| on_activate(window, cx))
            .children(self.children)
    }
}

// -- The content ------------------------------------------------------------------------------

/// The content of the window of a row: the header, the description, the blocks.
#[derive(IntoElement)]
pub struct RowWindowContent {
    id: SharedString,
    name: SharedString,
    crumb: SharedString,
    description: Option<SharedString>,
    note: Option<SharedString>,
    blocks: Vec<WindowBlock>,
    buttons: Option<HeaderButtons>,
}

impl RowWindowContent {
    /// `id` makes the identifiers of the buttons and actions unique in the window.
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        crumb: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            crumb: crumb.into(),
            description: None,
            note: None,
            blocks: Vec::new(),
            buttons: None,
        }
    }

    pub fn description(mut self, description: Option<impl Into<SharedString>>) -> Self {
        self.description = description.map(Into::into);
        self
    }

    /// A sentence set like the description: a setting with no live preview says so.
    pub fn note(mut self, note: Option<impl Into<SharedString>>) -> Self {
        self.note = note.map(Into::into);
        self
    }

    pub fn blocks(mut self, blocks: Vec<WindowBlock>) -> Self {
        self.blocks = blocks;
        self
    }

    /// The buttons of the header; without them (a preview) the header is the name and its crumb.
    pub fn buttons(mut self, buttons: Option<HeaderButtons>) -> Self {
        self.buttons = buttons;
        self
    }
}

/// A square button of the header: a 14 px icon that brightens under the pointer.
fn header_button(
    t: &Tokens,
    id: SharedString,
    glyph: Icon,
    tip: &'static str,
    on_click: OnAct,
) -> Stateful<gpui::Div> {
    let c = t.colors;
    let raised = c.raised;
    let (muted, strong) = (c.text_muted, c.text_strong);
    activatable_row(
        div()
            .id(id.clone())
            .group(id.clone())
            .flex_none()
            .size(px(HEADER_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(transparent_black())
            .rounded(px(t.radii.control))
            .hover(move |style| style.bg(raised))
            .tooltip(tooltip_text(tip))
            .child(
                icon(glyph, px(14.))
                    .text_color(muted)
                    .group_hover(id, move |style| style.text_color(strong)),
            ),
        t,
        move |window, cx| on_click(window, cx),
    )
}

/// The light table of a comparison: hairlines above each line and under the last, the label at the
/// left, the value at the right in the mono font, the current level in full.
fn table(t: &Tokens, rows: Vec<WindowRow>) -> gpui::Div {
    let c = t.colors;
    let count = rows.len();
    let mut table = div().w_full().flex().flex_col();
    for (at, row) in rows.into_iter().enumerate() {
        let ink = if row.current {
            c.text_strong
        } else {
            c.text_muted
        };
        table = table.child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(px(t.spacing.lg))
                .py(px(3.))
                .border_t_1()
                .border_color(c.border_subtle)
                .when(at + 1 == count, |line| {
                    line.border_b_1().border_color(c.border_subtle)
                })
                .text_color(ink)
                .child(div().min_w_0().child(row.label))
                .child(
                    div()
                        .flex_none()
                        .font_family(t.typography.mono.clone())
                        .text_size(px(t.typography.small))
                        .child(row.value),
                ),
        );
    }
    table
}

/// `was → now`, on one line, in the mono font: the old one and the arrow muted, the new one in full.
fn change(t: &Tokens, was: &str, now: &str) -> gpui::Div {
    let text = format!("{was} \u{2192} {now}");
    let start = was.len() + " \u{2192} ".len();
    let now_style = HighlightStyle {
        color: Some(t.colors.text_strong),
        ..Default::default()
    };
    div()
        .font_family(t.typography.mono.clone())
        .text_size(px(t.typography.small))
        .text_color(t.colors.text_muted)
        .child(
            StyledText::new(SharedString::from(text))
                .with_highlights([(start..start + now.len(), now_style)]),
        )
}

/// An action: its icon and its label in the colours of a link, a Tab stop, with its consequence, if
/// it has one, under the label.
fn action_line(t: &Tokens, id: SharedString, action: WindowAction) -> gpui::Div {
    let link = crate::link::colors(t);
    let (rest, hover) = (link.rest, link.hover);
    let on_click = action.on_click.clone();
    let line = activatable_row(
        div()
            .id(id.clone())
            .group(id.clone())
            .flex()
            .items_center()
            .gap(px(ICON_GAP))
            .min_h(px(ACTION_HEIGHT))
            // The line's own border (the focus ring) must not shift the icon off the gutter.
            .ml(px(-1.))
            .border_1()
            .border_color(transparent_black())
            .rounded(px(t.radii.sm))
            .text_color(rest)
            .hover(move |style| style.text_color(hover))
            .focus(move |style| style.text_color(hover))
            .child(
                icon(action.icon, px(SIGN))
                    .text_color(rest)
                    .group_hover(id, move |style| style.text_color(hover)),
            )
            .child(
                div()
                    .min_w_0()
                    .child(action.label.styled(FontWeight::BOLD, None)),
            ),
        t,
        move |window, cx| on_click(window, cx),
    );
    let mut wrap = div().flex().flex_col().items_start().child(line);
    if let Some(consequence) = action.consequence {
        // Aligned under the label, close to its action.
        wrap = wrap.child(
            div()
                .pl(px(SIGN + ICON_GAP))
                .mt(px(-2.))
                .mb(px(t.spacing.xs))
                .text_color(t.colors.text_muted)
                .child(consequence),
        );
    }
    wrap
}

fn block_view(t: &Tokens, id: &SharedString, at: usize, block: WindowBlock) -> gpui::Div {
    let c = t.colors;
    let mut body = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(ICON_GAP))
        .child(block.says.styled(FontWeight::SEMIBOLD, Some(c.text_strong)));
    body = match block.values {
        WindowValues::None => body,
        WindowValues::Table(rows) => body.child(table(t, rows)),
        WindowValues::Change { was, now } => body.child(change(t, &was, &now)),
    };
    if !block.actions.is_empty() {
        let mut actions = div().flex().flex_col().items_start();
        for (index, action) in block.actions.into_iter().enumerate() {
            actions = actions.child(action_line(
                t,
                SharedString::from(format!("{id}-block-{at}-action-{index}")),
                action,
            ));
        }
        body = body.child(actions);
    }
    // The gutter holds the sign, level with the first line; a block with no state leaves it empty.
    let gutter = div()
        .flex_none()
        .w(px(SIGN))
        .mt(px(3.))
        .children(block.sign.map(|sign| sign.render(t)));
    div()
        .flex()
        .items_start()
        .gap(px(t.spacing.md))
        .mt(px(BLOCK_GAP))
        .pt(px(BLOCK_GAP))
        .border_t_1()
        .border_color(c.border)
        .child(gutter)
        .child(body)
}

impl RenderOnce for RowWindowContent {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let c = t.colors;
        let mut header = div().flex().items_start().gap(px(t.spacing.xxs)).child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(t.typography.label))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text_strong)
                        .child(self.name),
                )
                .child(
                    div()
                        .text_size(px(t.typography.small))
                        .text_color(c.text_muted)
                        .child(self.crumb),
                ),
        );
        if let Some(buttons) = self.buttons {
            if let Some((to, on_click)) = buttons.toggle {
                let (glyph, tip) = match to {
                    WindowForm::Pane => (Icon::ToPane, "Show in the side pane"),
                    WindowForm::Floating => (Icon::ToFloat, "Show as a floating window"),
                };
                header = header.child(header_button(
                    &t,
                    SharedString::from(format!("{}-form", self.id)),
                    glyph,
                    tip,
                    on_click,
                ));
            }
            header = header.child(header_button(
                &t,
                SharedString::from(format!("{}-close", self.id)),
                Icon::Close,
                "Close",
                buttons.on_close,
            ));
        }
        let muted = |text: SharedString| {
            div()
                .mt(px(t.spacing.sm))
                .text_color(c.text_muted)
                .child(text)
        };
        let mut content = div()
            .w_full()
            .flex()
            .flex_col()
            .font_family(t.typography.font.clone())
            .text_size(px(t.typography.body))
            .line_height(px(t.typography.body * 1.5))
            .text_color(c.text)
            .child(header)
            .children(self.description.map(muted))
            .children(self.note.map(muted));
        for (at, one) in self.blocks.into_iter().enumerate() {
            content = content.child(block_view(&t, &self.id, at, one));
        }
        content
    }
}

// -- The two forms ----------------------------------------------------------------------------

/// The floating form: a popup of [`WIDTH`] px, `overlay`, one line of `border`, the popover shadow,
/// its own scroll past [`MAX_HEIGHT`]. The caller anchors it (under its target, above it when
/// there is no room) and makes it hold the pointer (`occlude`).
pub fn floating_frame(
    t: &Tokens,
    id: impl Into<ElementId>,
    content: impl IntoElement,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .w(px(WIDTH))
        .max_h(px(MAX_HEIGHT))
        .overflow_y_scroll()
        .p(px(t.spacing.lg))
        .border_1()
        .border_color(t.colors.border)
        .rounded(px(t.radii.md))
        .bg(t.colors.overlay)
        .shadow(vec![t.shadows.overlay.clone()])
        .child(content)
}

/// The pane form: the full height of the page, `surface`, a hairline on its left, 16 px of padding,
/// scrolling when the blocks are many.
pub fn pane_frame(t: &Tokens, id: impl Into<ElementId>, content: impl IntoElement) -> gpui::Div {
    div()
        .flex_none()
        .w(px(WIDTH))
        .h_full()
        .bg(t.colors.surface)
        .border_l_1()
        .border_color(t.colors.border_subtle)
        .child(
            ScrollArea::new(id)
                .unfocusable()
                .end_space(0.)
                .size_full()
                .child(div().p(px(t.spacing.xl)).child(content)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_of_a_sentence_are_the_only_bold_runs() {
        let says = Rich::new()
            .name("Panel")
            .text(" has its own value for this setting.");
        assert_eq!(says.to_text(), "Panel has its own value for this setting.");
        assert_eq!(says.name_ranges(), vec![0..5]);
        let label = Rich::new()
            .text("Make ")
            .name("All popups")
            .text(" use this value");
        assert_eq!(label.to_text(), "Make All popups use this value");
        let range = label.name_ranges()[0].clone();
        assert_eq!(&label.to_text()[range], "All popups");
        assert!(Rich::plain("Undo").name_ranges().is_empty());
    }

    #[test]
    fn a_name_is_found_where_its_bytes_are_whatever_the_letters() {
        let label = Rich::new().text("Open ").name("Élite").text(" ›");
        let range = label.name_ranges()[0].clone();
        assert_eq!(&label.to_text()[range], "Élite");
    }

    #[test]
    fn each_state_has_its_glyph_and_its_tint() {
        let t = Tokens::fallback();
        assert_eq!(RowSign::Kept.icon(), Icon::Kept);
        assert_eq!(RowSign::Own.icon(), Icon::Own);
        assert_eq!(RowSign::Unlinked.icon(), Icon::Unlink);
        assert_eq!(RowSign::Linked.icon(), Icon::Link);
        assert_eq!(RowSign::Unsaved.icon(), Icon::Unsaved);
        assert_eq!(RowSign::Kept.tint(&t), t.colors.warn);
        assert_eq!(RowSign::Own.tint(&t), t.colors.info);
        for muted in [RowSign::Unlinked, RowSign::Linked, RowSign::Unsaved] {
            assert_eq!(muted.tint(&t), t.colors.text_muted);
        }
    }

    #[test]
    fn a_target_is_named_with_the_state_of_its_row() {
        let target = RowTarget::new("t", "Shadow", Some(RowSign::Kept), |_, _| {});
        assert_eq!(
            target.accessible_label(),
            "Shadow: Another one has its own value"
        );
        let bare = RowTarget::new("t", "Screen", None, |_, _| {});
        assert_eq!(bare.accessible_label(), "Screen");
    }

    #[test]
    fn the_window_is_320_wide_and_its_header_buttons_fit_a_28_px_row() {
        assert_eq!(WIDTH, 320.);
        const { assert!(HEADER_BUTTON < TARGET_HEIGHT) };
        const { assert!(SIGN < HEADER_BUTTON) };
    }
}
