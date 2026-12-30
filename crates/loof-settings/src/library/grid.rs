//! The grid of the Library: the same items as the list, each on a card, for every tab.
//!
//! A card is the square preview made large, the name, the state and the controls of the item (what
//! its row holds, so the information is told once, on one or the other). A press on the card does
//! what a press on the row does ([`super::view::library_open_action`]); the card is a Tab stop like
//! the row.
//!
//! The choice between list and grid is one for the whole Library. It is a preference of the Settings
//! application, kept in `settings-ui.json` like the width of the column ([`crate::ui_prefs`]); a test
//! session keeps the default, the list.
//!
//! The grid needs room for two cards side by side. Where the column holds fewer (the panel of Carve,
//! the narrowest window beside a sheet) the list is drawn instead, whatever was chosen: the threshold
//! is the width of two cards, not a number of its own ([`columns`]). The cards are laid out in as
//! many columns as the column holds, and share what is left of its width.

use gpui::{
    AnyElement, Entity, FontWeight, Hsla, IntoElement, MouseButton, SharedString, div, prelude::*,
    px,
};
use loof_gpui_kit::choice_cards::Choice;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::segmented::Segmented;
use loof_gpui_kit::tokens::{Tokens, mix_hsla};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::catalog::{Card, Visual};
use loof_settings_model::route::LibraryTab;
use serde_json::Value;

use super::mini::{library_preview, setup_mini};
use super::setups::SCREEN_RATIO;
use super::view::{RowState, library_open_action};
use crate::app::Shell;
use crate::ui_prefs;

/// The key of the choice in `settings-ui.json`.
const LAYOUT_KEY: &str = "library-layout";

/// The narrowest a card is drawn: its preview is this less its margins.
const CARD_MIN_WIDTH: f32 = 200.;
/// The space between two cards, across and down.
const CARD_GAP: f32 = 16.;
/// The margin inside a card, around its preview and its text.
const CARD_PAD: f32 = 10.;
/// The least columns a grid has: below, it is a list.
const LEAST_COLUMNS: usize = 2;

/// How the items of a tab are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibraryLayout {
    /// One row per item, as every tab was before the grid.
    #[default]
    List,
    /// One card per item.
    Grid,
}

impl LibraryLayout {
    const ALL: [LibraryLayout; 2] = [LibraryLayout::List, LibraryLayout::Grid];

    fn id(self) -> &'static str {
        match self {
            LibraryLayout::List => "list",
            LibraryLayout::Grid => "grid",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|layout| layout.id() == id)
    }

    fn icon(self) -> Icon {
        match self {
            LibraryLayout::List => Icon::ViewList,
            LibraryLayout::Grid => Icon::ViewGrid,
        }
    }

    fn words(self) -> &'static str {
        match self {
            LibraryLayout::List => "Show as a list",
            LibraryLayout::Grid => "Show as a grid",
        }
    }

    /// The choice of the last session (the list during a test, and when nothing was saved).
    pub fn load() -> Self {
        if ui_prefs::test_session() {
            return Self::default();
        }
        ui_prefs::read(LAYOUT_KEY)
            .and_then(|value| value.as_str().and_then(Self::from_id))
            .unwrap_or_default()
    }

    /// Writes the choice, except during a test.
    fn store(self) {
        if ui_prefs::test_session() {
            return;
        }
        if let Err(error) = ui_prefs::write(LAYOUT_KEY, Value::from(self.id())) {
            eprintln!("[loof-settings] the layout of the Library is not saved: {error}");
        }
    }
}

/// How many cards a column `column` px wide holds across, `None` when it holds fewer than the grid
/// needs and the list is drawn.
pub(super) fn columns(column: f32) -> Option<usize> {
    let fit = ((column + CARD_GAP) / (CARD_MIN_WIDTH + CARD_GAP)).floor();
    (fit >= LEAST_COLUMNS as f32).then_some(fit as usize)
}

/// The width of one of `count` cards that share a column `column` px wide.
pub(super) fn card_width(column: f32, count: usize) -> f32 {
    ((column - CARD_GAP * (count as f32 - 1.)) / count as f32).floor()
}

impl Shell {
    /// The two-icon switch of the page header: list or grid, for every tab.
    pub(super) fn library_layout_switch(&self, entity: &Entity<Shell>) -> AnyElement {
        let entity = entity.clone();
        Segmented::new("library-layout")
            .choices(LibraryLayout::ALL.map(|layout| {
                Choice::new(layout.id(), "")
                    .icon(layout.icon())
                    .description(layout.words())
            }))
            .selected(self.library.layout.id())
            .on_select(move |id, _, cx| {
                if let Some(layout) = LibraryLayout::from_id(id) {
                    entity.update(cx, |shell, cx| {
                        shell.library.layout = layout;
                        layout.store();
                        cx.notify();
                    });
                }
            })
            .into_any_element()
    }

    /// The cards of a group, `count` across in a column `column` px wide.
    pub(super) fn library_render_cards(
        &self,
        t: &Tokens,
        cards: &[Card],
        column: f32,
        count: usize,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let width = card_width(column, count);
        // One row of cards at a time, not a wrapping row: a row has its width, so the text of a card
        // wraps at the width of the card and the cards of a row share their height.
        div()
            .flex()
            .flex_col()
            .gap(px(CARD_GAP))
            .children(cards.chunks(count).map(|row| {
                div()
                    .flex()
                    .gap(px(CARD_GAP))
                    .children(row.iter().map(|card| {
                        let state = self.library_row_state(card);
                        self.library_render_card(t, card, state, width, entity)
                    }))
            }))
            .into_any_element()
    }

    /// A card `width` px wide: the preview made large, the name, then the state and the controls on
    /// one line (they wrap under each other when the card is narrow).
    fn library_render_card(
        &self,
        t: &Tokens,
        card: &Card,
        state: RowState,
        width: f32,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let c = &t.colors;
        let tab = card.tab;
        let tinted = state == RowState::Active;
        let (rest, hover): (Hsla, Hsla) = if tinted {
            (
                mix_hsla(c.primary_500, 7., c.surface),
                mix_hsla(c.primary_500, 10., c.raised),
            )
        } else {
            (gpui::transparent_black(), c.control_bg_hover)
        };
        // The preview takes the card's width less its margins and its 1 px border.
        let side = width - 2. * (CARD_PAD + 1.);
        let mut title = div().flex().gap(px(8.)).min_w_0().child(
            div()
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.label))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_strong)
                .child(card.name.clone()),
        );
        if let Some(version) = &card.version {
            title = title.child(
                div().flex_none().flex().items_end().child(
                    div()
                        .text_size(px(t.typography.caption))
                        .text_color(c.text_faint)
                        .child(format!("v{version}")),
                ),
            );
        }
        let identity = div()
            .flex()
            .flex_col()
            // It takes the free height of a card taller than its own text, so the controls stay at the
            // foot and the name stays where the preview ends.
            .flex_1()
            .justify_start()
            .gap(px(3.))
            .min_w_0()
            .child(title)
            .children(card.row_byline().map(|byline| {
                div().flex().min_w_0().child(
                    div()
                        .min_w_0()
                        .ellipsis()
                        .text_size(px(t.typography.small))
                        .text_color(c.text_muted)
                        .child(byline),
                )
            }))
            // An Effect says where it plays with its tags.
            .when(
                tab == LibraryTab::Effects && !card.traits.is_empty(),
                |identity| identity.child(super::view::tag_chips(t, &card.traits)),
            )
            // A Module and a Setup are told apart by what they hold: their traits stay, as on the row, on
            // one line (the tooltip has them whole).
            .when(
                matches!(tab, LibraryTab::Modules | LibraryTab::Setups) && !card.traits.is_empty(),
                |identity| {
                    let traits = SharedString::from(card.traits.join(" · "));
                    identity.child(
                        div()
                            .id(SharedString::from(format!("card-traits-{}", card.id)))
                            .min_w_0()
                            .ellipsis()
                            .text_size(px(t.typography.caption))
                            .text_color(c.text_muted)
                            .tooltip(tooltip_text(traits.clone()))
                            .child(traits),
                    )
                },
            );
        let tag = self.library_row_tag(t, card, state);
        let actions = self.library_row_actions(card, entity);
        let footer = (tag.is_some() || !actions.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .min_h(px(28.))
                .children(tag)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .ml_auto()
                        // The controls are siblings of the body: pressing them does not open the card.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .children(actions),
                )
        });
        // The preview lives in a box of fixed size, from the width of the card and the proportion of its
        // tab (a screen for a Setup, a square for the others), the drawing centered in it: the text under
        // it starts at the same height on every card of a row, whatever the drawing is.
        let height = if matches!(card.visual, Visual::Setup { .. }) {
            (side * SCREEN_RATIO).floor()
        } else {
            side
        };
        let drawing = match &card.visual {
            Visual::Setup { look, sketch, .. } => {
                setup_mini(t, look.as_ref(), sketch.as_ref(), side, height)
            }
            visual => library_preview(t, visual, &card.id, &card.name, side, tinted),
        };
        let preview = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(side))
            .h(px(height))
            .overflow_hidden()
            .child(drawing);
        loof_gpui_kit::focus::activatable_row(
            div()
                .id(SharedString::from(format!(
                    "card-open-{}-{}",
                    super::view::tab_id(tab),
                    card.id
                )))
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(10.))
                .w(px(width))
                .p(px(CARD_PAD))
                .rounded(px(t.radii.md))
                .border_1()
                .border_color(if tinted {
                    c.control_border_selected
                } else {
                    c.border_subtle
                })
                .bg(rest)
                .hover(move |card| card.bg(hover)),
            t,
            library_open_action(card, entity),
        )
        .child(preview)
        .child(identity)
        .children(footer)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_needs_the_width_of_two_cards_and_their_gap() {
        let two = 2. * CARD_MIN_WIDTH + CARD_GAP;
        assert_eq!(columns(two), Some(2));
        assert_eq!(columns(two - 1.), None);
        assert_eq!(columns(0.), None);
        assert_eq!(columns(3. * CARD_MIN_WIDTH + 2. * CARD_GAP), Some(3));
    }

    #[test]
    fn the_cards_share_the_column_without_overflowing_it() {
        for column in [416., 464., 556., 772., 904.] {
            let count = columns(column).expect("a grid");
            let width = card_width(column, count);
            assert!(width >= CARD_MIN_WIDTH, "{column}: {width}");
            assert!(
                width * count as f32 + CARD_GAP * (count as f32 - 1.) <= column,
                "{column}"
            );
        }
    }

    #[test]
    fn the_layout_is_named_by_its_id_and_the_list_is_the_default() {
        assert_eq!(LibraryLayout::default(), LibraryLayout::List);
        for layout in LibraryLayout::ALL {
            assert_eq!(LibraryLayout::from_id(layout.id()), Some(layout));
        }
        assert_eq!(LibraryLayout::from_id("tiles"), None);
    }
}
