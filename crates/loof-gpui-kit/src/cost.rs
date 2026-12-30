//! Cost marks of a change: ↻ restart (amber), ◐ live preview (blue),
//! ⚡ immediate (green). Same mark in the sidebar, the changes panel and next to titles.

use gpui::{App, Hsla, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px};

use crate::icons::{Icon, icon};
use crate::tokens::{Tokens, alpha_hsla, tokens};

/// Cost of a setting change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cost {
    /// ↻ Requires a restart.
    Restart,
    /// ◐ Live preview on the desktop.
    Live,
    /// ⚡ Applied immediately.
    Instant,
}

impl Cost {
    pub const ALL: [Cost; 3] = [Cost::Restart, Cost::Live, Cost::Instant];

    /// Character of the mark, for contexts without icons (plain text, logs).
    pub fn glyph(self) -> char {
        match self {
            Cost::Restart => '↻',
            Cost::Live => '◐',
            Cost::Instant => '⚡',
        }
    }

    /// Short label of the legend (English: application texts).
    pub fn label(self) -> &'static str {
        match self {
            Cost::Restart => "Needs a restart",
            Cost::Live => "Live preview",
            Cost::Instant => "Applied immediately",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Cost::Restart => Icon::Restart,
            Cost::Live => Icon::Live,
            Cost::Instant => Icon::Instant,
        }
    }

    pub fn color(self, tokens: &Tokens) -> Hsla {
        match self {
            Cost::Restart => tokens.cost.restart,
            Cost::Live => tokens.cost.live,
            Cost::Instant => tokens.cost.instant,
        }
    }

    /// The highest cost of a set: restart > preview > immediate. Used for the adaptive
    /// button and the chip of a section that accumulates several costs.
    pub fn highest(costs: impl IntoIterator<Item = Cost>) -> Option<Cost> {
        costs.into_iter().min_by_key(|cost| match cost {
            Cost::Restart => 0,
            Cost::Live => 1,
            Cost::Instant => 2,
        })
    }
}

/// Cost chip: tinted pill with the icon, possibly followed by the label.
#[derive(IntoElement)]
pub struct CostBadge {
    cost: Cost,
    compact: bool,
    label: Option<SharedString>,
}

impl CostBadge {
    pub fn new(cost: Cost) -> Self {
        Self {
            cost,
            compact: false,
            label: None,
        }
    }

    /// 15 px instead of 17 (sidebar rows).
    pub fn small(mut self) -> Self {
        self.compact = true;
        self
    }

    /// Adds the standard label of the cost ("Needs a restart"…).
    pub fn with_label(mut self) -> Self {
        self.label = Some(self.cost.label().into());
        self
    }

    /// Adds a custom label ("2 changes").
    pub fn labelled(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl RenderOnce for CostBadge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let color = self.cost.color(&t);
        let height = match (self.compact, self.label.is_some()) {
            (_, true) => 20.,
            (true, false) => 15.,
            (false, false) => 17.,
        };
        let glyph = if self.compact { 9. } else { 11. };
        let mut badge = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .h(px(height))
            .min_w(px(height))
            .px(px(if self.label.is_some() { 8. } else { 3. }))
            .when(self.label.is_some(), |b| b.pl(px(6.)))
            .rounded(px(t.radii.pill))
            .border_1()
            .border_color(alpha_hsla(color, 0.40))
            .bg(alpha_hsla(color, 0.15))
            .text_color(color)
            .text_size(px(t.typography.caption))
            .font_weight(if self.label.is_some() {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::BOLD
            })
            .line_height(px(10.))
            .child(icon(self.cost.icon(), px(glyph)).text_color(color));
        if let Some(label) = self.label {
            badge = badge.child(label);
        }
        badge
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_outranks_live_outranks_instant() {
        assert_eq!(
            Cost::highest([Cost::Instant, Cost::Live, Cost::Restart]),
            Some(Cost::Restart)
        );
        assert_eq!(Cost::highest([Cost::Instant, Cost::Live]), Some(Cost::Live));
        assert_eq!(Cost::highest([]), None);
    }

    #[test]
    fn marks_are_distinct() {
        let glyphs: Vec<char> = Cost::ALL.iter().map(|c| c.glyph()).collect();
        assert_eq!(glyphs, ['↻', '◐', '⚡']);
        let t = Tokens::fallback();
        assert_ne!(Cost::Restart.color(&t), Cost::Live.color(&t));
        assert_ne!(Cost::Live.color(&t), Cost::Instant.color(&t));
    }
}
