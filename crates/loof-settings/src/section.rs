//! The grammar of a page made of groups of rows (System; Updates and the Library follow): the same
//! gutter, the same title with its rule, the same row.
//!
//! The row has the anatomy of Carve's ([`crate::carve::look::row_view`]): 44 px at least, the control
//! on the right in a column that never moves, the sentence in the window its name opens.
//!
//! ```text
//! Start with Windows ?                                                  [ on ]   label, help, cost mark, control
//! Hide the native taskbar ? ↻                                           [ off ]
//! Damaged installation ?        Last repair: 4 Nov, 22:27, repaired.  [Repair…]  a reading column, when wide
//! While an app is fullscreen ? ↻                                  [Normal|Eco|…]
//! Other apps stay as they are.                                                   the exception of the segment
//! ```
//!
//! - The **help** holds every explanatory sentence, and, for a setting, its default at the end
//!   (`Default: Off.`). Under the label stands a line for a **state** only (`Turned off in Windows'
//!   Startup apps`, a phase, the warning of a restart that costs a draft), or for the values of a
//!   segment that do not explain themselves.
//! - The **reading column** sits between the label and the control: the last repair, a path cut in
//!   the middle and whole in its bubble.
//! - A draft that differs from the saved state puts a `warn` dot in the margin (a state is
//!   never orchid). The cost is a bare glyph after the label, for what needs Save and restart; no
//!   glyph means it applies at once. The window never gets narrower than 704 px (520 for the page),
//!   and a row never stacks: the label, the reading and the control keep their columns, and it is
//!   the reading, which shrinks to nothing, that gives the room.

use gpui::{
    AnyElement, ElementId, FocusHandle, FontWeight, Hsla, IntoElement, SharedString, div,
    prelude::*, px,
};
use loof_gpui_kit::cost::Cost;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::icons::icon;
use loof_gpui_kit::tokens::Tokens;
use loof_gpui_kit::tooltip::tooltip_text;

use crate::carve::look::row_view::layout::MIN_HEIGHT;

mod part;
pub(crate) use part::{Part, Parts};

/// The space above the first group of a page, and below the last of the pages that end (Home): one
/// figure for every rubric, which the opening height adds up (`layout::opening_size`).
pub(crate) const PAGE_TOP: f32 = 20.;
pub(crate) const PAGE_BOTTOM: f32 = 20.;
/// The space between two groups.
pub(crate) const GROUP_GAP: f32 = 24.;
/// The height of a row at least: Carve's.
pub(crate) const ROW_HEIGHT: f32 = MIN_HEIGHT;
/// The column of the control of a row without a reading column, at least, in Settings (Carve's is
/// narrower: its panel is). With a reading the control keeps its natural width.
pub(crate) const CONTROL_WIDTH: f32 = 216.;
/// The column of the label when the row has a reading column: the readings line up from a row to
/// the next.
pub(crate) const LABEL_COLUMN: f32 = 216.;
/// The gap between the label, the reading and the control.
const COLUMN_GAP: f32 = 16.;
/// The longest short sentence of a page, in characters: a line under a label wraps rather than cut
/// what explains the row, and the words are kept short enough not to need it.
#[cfg(test)]
pub(crate) const HINT_MAX: usize = 100;

/// The title of a group: 13 px semibold, muted like Carve's, its subtitle beside it when it teaches
/// something, a rule under both.
pub(crate) fn section_head(t: &Tokens, title: &str, subtitle: Option<&str>) -> AnyElement {
    let c = &t.colors;
    div()
        .flex()
        .items_baseline()
        .gap(px(12.))
        .pb(px(8.))
        .border_b_1()
        .border_color(c.border_subtle)
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(t.typography.label))
                .text_color(c.text_muted)
                .child(SharedString::from(title.to_owned())),
        )
        .children(subtitle.map(|text| {
            div()
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.small))
                .text_color(c.text_muted)
                .child(SharedString::from(text.to_owned()))
        }))
        .into_any_element()
}

/// What the reading column says: a short text, and the whole of it in a bubble when it is cut.
pub(crate) struct Reading {
    pub text: SharedString,
    pub whole: Option<SharedString>,
    /// A state dot before the text (the last run of the performance recipe: ok or warn).
    pub dot: Option<Hsla>,
}

/// A row of a group; [`Row::render`] draws it.
pub(crate) struct Row {
    pub id: SharedString,
    pub label: SharedString,
    /// What the line is: the sentence of the window its name opens ([`Shell::page_row`]). No line
    /// keeps a `?` beside its name.
    pub about: Option<SharedString>,
    /// The target that stands for the label, once the page has made it.
    pub name: Option<AnyElement>,
    /// What needs Save and restart; `None` applies at once.
    pub cost: Option<Cost>,
    /// One line under the label, for a state or for the values of a segment.
    pub hint: Option<SharedString>,
    /// The hint stands for a loss or a risk (`warn` tone).
    pub warn: bool,
    /// Between the label and the control.
    pub reading: Option<Reading>,
    /// A line of its own under the hint (a phase, the state dot of the performance recipe).
    pub note: Option<AnyElement>,
    /// The draft differs from the saved state.
    pub unsaved: bool,
    pub error: Option<SharedString>,
    /// The line takes the keyboard focus when a link sends the user to it (`Go to…`); the next Tab
    /// reaches its control.
    pub focus: Option<FocusHandle>,
    pub control: AnyElement,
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
            about: None,
            name: None,
            cost: None,
            hint: None,
            warn: false,
            reading: None,
            note: None,
            unsaved: false,
            error: None,
            focus: None,
            control,
        }
    }

    pub fn about(mut self, about: impl Into<SharedString>) -> Self {
        self.about = Some(about.into());
        self
    }

    pub fn cost(mut self, cost: Option<Cost>) -> Self {
        self.cost = cost;
        self
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// The hint in the `warn` tone: it says what the action loses.
    pub fn warn(mut self, warn: bool) -> Self {
        self.warn = warn;
        self
    }

    /// The reading column.
    pub fn reading(mut self, text: impl Into<SharedString>) -> Self {
        self.reading = Some(Reading {
            text: text.into(),
            whole: None,
            dot: None,
        });
        self
    }

    /// The reading column holds a state: a `dot` before `text`, and `whole` in the bubble.
    pub fn reading_state(
        mut self,
        dot: Hsla,
        text: impl Into<SharedString>,
        whole: impl Into<SharedString>,
    ) -> Self {
        self.reading = Some(Reading {
            text: text.into(),
            whole: Some(whole.into()),
            dot: Some(dot),
        });
        self
    }

    /// The reading column holds a shortened form of `whole` (a path).
    pub fn reading_cut(
        mut self,
        text: impl Into<SharedString>,
        whole: impl Into<SharedString>,
    ) -> Self {
        self.reading = Some(Reading {
            text: text.into(),
            whole: Some(whole.into()),
            dot: None,
        });
        self
    }

    pub fn note(mut self, note: Option<AnyElement>) -> Self {
        self.note = note;
        self
    }

    pub fn unsaved(mut self, unsaved: bool) -> Self {
        self.unsaved = unsaved;
        self
    }

    pub fn error(mut self, error: Option<String>) -> Self {
        self.error = error.map(SharedString::from);
        self
    }

    pub fn focus(mut self, focus: Option<FocusHandle>) -> Self {
        self.focus = focus;
        self
    }

    /// The line as it stands. One that says what it is (`about`) goes through
    /// [`Shell::page_row`], which makes its name the target of that window.
    pub fn render(self, t: &Tokens) -> AnyElement {
        debug_assert!(
            self.about.is_none() || self.name.is_some(),
            "the row {} says what it is: Shell::page_row draws it",
            self.id
        );
        let c = &t.colors;
        let element = ElementId::from(self.id.clone());
        let reading = self.reading;
        let label = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(t.typography.label))
            .text_color(c.text)
            // Hung in the margin, so that a draft moves nothing.
            .children(self.unsaved.then(|| {
                div()
                    .id((element.clone(), "unsaved"))
                    .absolute()
                    .left(px(-14.))
                    .top(px(5.))
                    .size(px(6.))
                    .rounded_full()
                    .bg(c.warn)
                    .tooltip(tooltip_text("Not saved yet"))
            }))
            .child(match self.name {
                Some(name) => div().min_w_0().child(name),
                None => div().min_w_0().child(self.label),
            })
            .children(self.cost.map(|cost| {
                div()
                    .id((element.clone(), "cost"))
                    .flex_none()
                    .child(icon(cost.icon(), px(13.)).text_color(cost.color(t)))
                    .tooltip(tooltip_text(cost_tip(cost)))
            }));
        let under = self.hint.map(|text| {
            div()
                .id((element.clone(), "hint"))
                .min_w_0()
                .text_size(px(t.typography.small))
                .line_height(px(14.))
                .text_color(if self.warn { c.warn } else { c.text_muted })
                .child(text)
                .into_any_element()
        });
        let heading = div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(label)
            .children(under)
            .children(self.note);
        // With a reading column the label has a defined width, so that the readings line up from a row
        // to the next; without one it takes the room the control leaves.
        let has_reading = reading.is_some();
        let heading = if has_reading {
            heading.w(px(LABEL_COLUMN)).flex_none()
        } else {
            heading.flex_1()
        };
        // The text of the reading sits in a block of its own inside a `flex_1` box: GPUI caches the
        // cut of an `.ellipsis()` text from its first measure, and one set straight on a flex child
        // keeps a narrow first cut after the box has grown.
        let top = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(COLUMN_GAP))
            .child(heading)
            .children(reading.map(|reading| {
                div()
                    .id((element.clone(), "reading"))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .children(
                        reading
                            .dot
                            .map(|dot| div().flex_none().size(px(8.)).rounded_full().bg(dot)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().ellipsis().child(reading.text)),
                    )
                    .when_some(reading.whole, |line, whole| {
                        line.tooltip(tooltip_text(whole))
                    })
            }))
            .child(
                // The control keeps its natural width and its right edge; a row without a reading
                // gives it a column of at least `CONTROL_WIDTH`.
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .when(!has_reading, |column| column.min_w(px(CONTROL_WIDTH)))
                    .child(self.control),
            );
        let line = div().id(ElementId::from(SharedString::from(format!(
            "line-{}",
            self.id
        ))));
        let line = match &self.focus {
            Some(handle) => line.track_focus(handle),
            None => line,
        };
        line.w_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(4.))
            .min_h(px(ROW_HEIGHT))
            .py(px(4.))
            .border_b_1()
            .border_color(c.border_subtle)
            .child(top)
            .children(self.error.map(|message| {
                div()
                    .text_size(px(t.typography.small))
                    .text_color(c.danger)
                    .child(message)
            }))
            .into_any_element()
    }
}

/// What the cost glyph says.
fn cost_tip(cost: Cost) -> &'static str {
    match cost {
        Cost::Restart => "Needs a restart: Save and restart applies it",
        other => other.label(),
    }
}

/// `text` shortened to `max` characters by cutting out its middle, so that a path keeps its drive and
/// its file name. Unchanged when it fits.
pub(crate) fn shorten_middle(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max || max < 8 {
        return text.to_owned();
    }
    let keep = max - 1;
    let head = keep.div_ceil(2);
    let tail = keep - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{start}\u{2026}{end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_keeps_its_two_ends_and_loses_its_middle() {
        let path = r"C:\Users\alex\AppData\Roaming\gloof-profile-night\gloof.toml";
        assert_eq!(shorten_middle(path, 200), path);
        let short = shorten_middle(path, 30);
        assert_eq!(short.chars().count(), 30);
        assert!(short.starts_with(r"C:\Users\ale"));
        assert!(short.ends_with(r"\gloof.toml"));
        assert!(short.contains('\u{2026}'));
        // Too small a budget keeps the text whole rather than cutting it to nothing.
        assert_eq!(shorten_middle(path, 4), path);
    }

    #[test]
    fn the_page_margin_is_one_figure_for_every_rubric() {
        assert_eq!(PAGE_TOP, 20.);
        assert_eq!(PAGE_BOTTOM, PAGE_TOP);
    }

    /// The row never pushes its control out of the page: at the narrowest page the label column,
    /// the control column and the two gaps leave the reading nothing, but still fit.
    #[test]
    fn a_row_with_a_reading_fits_the_narrowest_page() {
        let t = Tokens::fallback();
        let page = crate::nav_mode::min_width()
            - crate::nav_mode::SIDEBAR_WIDTH
            - 2. * t.spacing.page_padding;
        assert_eq!(page, 464.);
        assert!(LABEL_COLUMN + COLUMN_GAP + COLUMN_GAP + CONTROL_WIDTH <= page);
        // At the opening width the reading keeps some room.
        let opening = 660.;
        assert_eq!(
            opening - (LABEL_COLUMN + 2. * COLUMN_GAP + CONTROL_WIDTH),
            196.
        );
    }

    #[test]
    fn the_row_is_carves_row_with_a_wider_column() {
        use crate::carve::look::row_view::layout::CONTROL;
        assert_eq!(ROW_HEIGHT, MIN_HEIGHT);
        const { assert!(CONTROL_WIDTH > CONTROL) };
    }
}
