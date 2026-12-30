//! `Change Theme`: the modal that changes the Theme the page
//! `Theme` edits.
//!
//! ```text
//! Change Theme
//! ┌──────────────────────────────────────┬───────────────────────────┐
//! │ [Gloof · In use] [Daylight] [Nord]   │  ┌─────────────────────┐  │
//! │ [Catppuccin]     [Everforest] …      │  │  the desktop of the │  │   the miniature of the
//! │                                      │  │  Theme: Bar, popup, │  │   Library, large: what is
//! │                                      │  │  Dock               │  │   not on screen now
//! │                                      │  └─────────────────────┘  │
//! │                                      │  Nord                     │
//! │                                      │  by gloof · Opaque · …    │
//! └──────────────────────────────────────┴───────────────────────────┘
//!                                                     [Cancel] [Apply]
//! ```
//!
//! Where the body of the dialog does not hold the desktop beside one card at its least width
//! ([`desktop_fits`]: the compact form, a narrow full window), the desktop is left out, as the
//! showcase of the page leaves its card out: the real desktop previews the pick all the same.
//!
//! ```text
//! Change Theme
//! ┌───────────────────────────────┐
//! │ [Gloof · In use] [Daylight]   │   the cards on the whole width, two columns
//! │ [Nord]           [Catppuccin] │   in the compact form
//! ├───────────────────────────────┤
//! │ Nord                          │
//! │ by gloof · Opaque · …         │
//! └───────────────────────────────┘
//!                  [Cancel] [Apply]
//! ```
//!
//! A right click, the Menu key or `Shift+F10` on a card opens its menu, `Duplicate`
//! (`theme_card_menu.rs`). A click on a card previews the Theme on the desktop at once, as the gallery did: it is the draft's
//! base, an unsaved change like any other, and `Save` keeps it. `Apply` closes the modal on that
//! choice; `Cancel`, Escape and a click outside give the draft the base it had when the modal
//! opened. The cards are the Themes of the Library, the saved one first ([`theme_cards`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::dialog::Dialog;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::catalog::{self, Card, Query, ThemePreview, Visual};
use loof_settings_model::route::LibraryTab;

use super::inspector::press;
use super::recipe_view::{theme_order, theme_tag, theme_tag_element};
use crate::app::Shell;
use crate::library::mini::theme_mini;
use crate::library::theme_card::theme_card;

/// The side of the desktop shown on the right.
pub(super) const DESKTOP: f32 = 360.;
/// The width of the dialog that offers a fresh copy.
const COPY_OFFER_WIDTH: f32 = 420.;
/// The narrowest a card gets: the grid takes as many columns as fit at this width.
pub(super) const CARD_MIN: f32 = 200.;
/// The narrowest a card gets where the desktop is left out: the width the card is drawn for
/// (`theme_card`), so that the body of the compact form (412 px) holds two columns, names whole.
pub(super) const CARD_MIN_NARROW: f32 = crate::library::theme_card::BASE_WIDTH;
/// What the card of the dialog takes of the window's height where the desktop is left out, besides
/// the grid: the margin of the veil, the card's padding, its title and description, the rule, the
/// words of the Theme shown (its name, its byline, three lines of description), the actions and
/// the gaps between them.
const NARROW_CHROME: f32 = 320.;
/// The least height the grid keeps there: a row of cards and the top of the next.
const NARROW_GRID_MIN: f32 = 150.;
/// What the ring of a card adds around it, on both sides: its border and its padding, then the
/// focus ring of `press` around the tile (a border and the padding that gives it up). Leaving the
/// latter out sent the second card of the compact form to the next row (review of 18 Dec).
pub(super) const RING: f32 = 2. * (2. + 2.) + 2. * (1. + 1.);
/// The space between two cards, across as down.
const GAP: f32 = 12.;

/// The modal, while it is open.
#[derive(Debug)]
pub(crate) struct ThemeModal {
    /// The draft's base when the modal opened: what `Cancel` gives back.
    opened_with: Option<String>,
    /// The Theme the right column shows: the last one clicked, or the one a link led to.
    shown: Option<String>,
    /// The width the grid was last painted at: the cards share it.
    grid_width: Rc<Cell<f32>>,
    /// Where the card of the dialog was last laid out (`theme_modal_selftest.rs`).
    card: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
}

impl ThemeModal {
    /// Where the card of the dialog was last laid out, and the width its grid got.
    pub(super) fn laid_out(&self) -> Option<(gpui::Bounds<gpui::Pixels>, f32)> {
        Some((self.card.get()?, self.grid_width.get()))
    }
}

/// Does the body of the dialog, `body` px wide, hold the desktop beside the cards? Only where it
/// holds the desktop ([`DESKTOP`]) and one card at its least width ([`CARD_MIN`] and its ring),
/// `gap` apart: the rule of every preview beside its words ([`crate::layout::Beside`]). Under that
/// the grid would be cut (cards cropped, names unreadable), so the desktop is left out.
pub(crate) fn desktop_fits(body: f32, gap: f32) -> bool {
    crate::layout::Beside {
        preview: DESKTOP,
        words: CARD_MIN + RING,
        gap,
    }
    .fits(body)
}

/// The height of the grid where the desktop is left out, in a window `viewport` px high: what the
/// rest of the card leaves ([`NARROW_CHROME`]), so that the words and the actions stay in the
/// window.
pub(crate) fn narrow_grid_height(viewport: f32) -> f32 {
    (viewport - NARROW_CHROME).clamp(NARROW_GRID_MIN, 620.)
}

/// The width of a card in a grid `width` px wide: as many columns as fit at `least` ([`CARD_MIN`],
/// or [`CARD_MIN_NARROW`] where the desktop is left out), `GAP` apart, then widened together to
/// span the grid (owner's review of 17 Dec: no empty band beside the desktop). A grid narrower
/// than one card at `least` gets a card of its own width: a card is never cut.
pub(crate) fn card_width(width: f32, least: f32) -> f32 {
    let smallest = (least + RING).min(width.max(RING + 1.));
    let columns = ((width + GAP) / (smallest + GAP)).floor().max(1.);
    // A hair less than the share, so that rounding never sends the last card to the next row.
    (((width - GAP * (columns - 1.)) / columns).floor() - 0.5).max(smallest) - RING
}

/// The base Themes of the Library, the saved one first, then in the Library's order.
pub(crate) fn theme_cards(shell: &Shell) -> Vec<Card> {
    let saved = shell.settings.composition().active().base.clone();
    let mut cards: Vec<Card> =
        catalog::groups(&shell.settings, LibraryTab::Themes, &Query::default())
            .into_iter()
            .flat_map(|group| group.cards)
            .filter(|card| matches!(card.visual, Visual::Theme { layer: None, .. }))
            .collect();
    let order = theme_order(cards.iter().map(|card| card.id.as_str()), saved.as_deref());
    let mut slots: Vec<Option<Card>> = cards.drain(..).map(Some).collect();
    order
        .into_iter()
        .filter_map(|index| slots.get_mut(index).and_then(Option::take))
        .collect()
}

/// The preview of a card that draws a Theme.
pub(crate) fn preview_of(card: &Card) -> Option<&ThemePreview> {
    match &card.visual {
        Visual::Theme { preview, .. } => Some(preview),
        _ => None,
    }
}

impl Shell {
    /// The description the Theme's author wrote, when there is one.
    pub(crate) fn theme_description(&self, id: &str) -> Option<String> {
        self.settings
            .library()?
            .theme(id)?
            .description
            .clone()
            .filter(|description| !description.trim().is_empty())
    }

    /// `Change Theme`, or a link to a Theme the draft does not use (`shown`): the modal opens.
    pub(crate) fn look_theme_modal_open(&mut self, shown: Option<String>, cx: &mut Context<Self>) {
        if self.look.theme_modal.is_some() || self.refuse_while_trying_on(cx) {
            return;
        }
        let opened_with = self.settings.active_theme_id().map(str::to_owned);
        self.look.theme_modal = Some(ThemeModal {
            shown: shown.or_else(|| opened_with.clone()),
            opened_with,
            grid_width: Rc::new(Cell::new(0.)),
            card: Rc::new(Cell::new(None)),
        });
        cx.notify();
    }

    /// A card is clicked: the desktop previews it at once, the right column shows it.
    pub(crate) fn look_theme_modal_pick(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(modal) = self.look.theme_modal.as_mut() else {
            return;
        };
        modal.shown = Some(id.to_owned());
        if self.settings.active_theme_id() != Some(id) {
            self.theme_choose(id, cx);
        }
        cx.notify();
    }

    /// `Apply`: the choice stays in the unsaved changes; `Save` keeps it.
    pub(crate) fn look_theme_modal_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.look.theme_modal.take().is_some() {
            window.focus(&self.root_focus);
            self.tour_note_theme(cx);
            cx.notify();
        }
    }

    /// `Cancel`, Escape, a click outside: the draft gets back the base it had.
    pub(crate) fn look_theme_modal_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.look.theme_modal.take() else {
            return;
        };
        if let Some(base) = modal.opened_with
            && self.settings.active_theme_id() != Some(base.as_str())
        {
            self.theme_choose(&base, cx);
        }
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// The modal, over the window, while it is open.
    pub(crate) fn look_theme_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let modal = self.look.theme_modal.as_ref()?;
        let (shown, measured) = (modal.shown.clone(), modal.grid_width.clone());
        let card_area = modal.card.clone();
        let t = tokens(cx);
        let cards = theme_cards(self);
        let chosen = self.settings.active_theme_id().map(str::to_owned);
        let saved = self.settings.composition().active().base.clone();
        // Large, as every modal edit (at least 80 % of the window).
        let viewport = window.viewport_size();
        // The veil covers the page, not the sidebar of the full window: the card measures that.
        let page = if self.is_extended() {
            f32::from(viewport.width) - self.sidebar_shown_width()
        } else {
            f32::from(viewport.width)
        };
        let width = (page * 0.86).max(720.);
        // What the page leaves the body: the desktop stands beside the cards only where both fit.
        let body = loof_gpui_kit::dialog::body_width(width, page, &t);
        let beside = desktop_fits(body, t.spacing.lg);
        let height = if beside {
            (f32::from(viewport.height) * 0.62).clamp(360., 620.)
        } else {
            narrow_grid_height(f32::from(viewport.height))
        };
        // Before the first paint, the width the grid is likely to get.
        let painted = measured.get();
        let grid_width = if painted > 0. {
            painted
        } else if beside {
            body - DESKTOP - t.spacing.lg
        } else {
            body
        };
        let card_width = card_width(grid_width, if beside { CARD_MIN } else { CARD_MIN_NARROW });

        let mut tiles: Vec<AnyElement> = Vec::new();
        for card in &cards {
            let Some(preview) = preview_of(card) else {
                continue;
            };
            let tag = theme_tag(&card.id, chosen.as_deref(), saved.as_deref())
                .map(|tag| theme_tag_element(tag, &t));
            let on = shown.as_deref() == Some(card.id.as_str());
            let id = card.id.clone();
            let name = SharedString::from(card.name.clone());
            // The ring of the card shown on the right is its own border: `press` keeps the border of
            // what it wraps for the focus ring.
            let ring = div()
                .rounded(px(t.radii.md + 3.))
                .p(px(2.))
                .border_2()
                .border_color(if on {
                    t.colors.control_border_selected
                } else {
                    gpui::transparent_black()
                })
                .child(theme_card(preview, &card.name, card_width, tag));
            let handle = self.look_theme_card_focus(&card.id, cx);
            let tile = div()
                .id(SharedString::from(format!("look-theme-modal-{}", card.id)))
                .flex_none()
                .rounded(px(t.radii.md + 4.))
                .track_focus(&handle)
                .tooltip(tooltip_text(name))
                .child(ring);
            let tile = press(tile, &t, cx, move |shell, _, cx| {
                shell.look_theme_modal_pick(&id, cx)
            })
            // Its menu: `Duplicate`, by a right click, the Menu key or `Shift+F10`.
            .on_mouse_down(gpui::MouseButton::Right, {
                let theme = card.id.clone();
                cx.listener(move |shell, event: &gpui::MouseDownEvent, window, cx| {
                    shell.look_open_theme_card_menu(&theme, Some(event.position), window, cx);
                    cx.stop_propagation();
                })
            })
            .on_key_down({
                let theme = card.id.clone();
                cx.listener(move |shell, event: &gpui::KeyDownEvent, window, cx| {
                    if handle.is_focused(window) && super::theme_card_menu::opens_menu(event) {
                        shell.look_open_theme_card_menu(&theme, None, window, cx);
                        cx.stop_propagation();
                    }
                })
            });
            let menu = self.look_theme_card_menu(&t, &card.id, cx);
            tiles.push(
                div()
                    .relative()
                    .flex_none()
                    .child(tile)
                    .children(menu)
                    .into_any_element(),
            );
        }
        let grid = div()
            .id("look-theme-modal-grid")
            .min_w_0()
            .h(px(height))
            .map(|grid| if beside { grid.flex_1() } else { grid.w_full() })
            .overflow_y_scroll()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_wrap()
                    .gap(px(GAP))
                    .child(width_probe(measured))
                    .children(tiles),
            );

        let aside = cards
            .iter()
            .find(|card| shown.as_deref() == Some(card.id.as_str()))
            .and_then(|card| Some((card, preview_of(card)?)))
            .map(|(card, preview)| {
                let description = self.theme_description(&card.id);
                let words = theme_words(&t, card, description);
                if beside {
                    desktop_column(&t, preview, words)
                } else {
                    // The desktop is left out: the words alone, under the cards and a rule.
                    words
                        .w_full()
                        .pt(px(t.spacing.sm))
                        .border_t_1()
                        .border_color(t.colors.border_subtle)
                        .into_any_element()
                }
            });

        let (apply, cancel, dismiss) = (cx.entity(), cx.entity(), cx.entity());
        let cancel_button = Button::new("look-theme-modal-cancel", "Cancel")
            .small()
            .on_click(move |window, cx| {
                cancel.update(cx, |shell, cx| shell.look_theme_modal_cancel(window, cx));
            });
        let apply_button = Button::new("look-theme-modal-apply", "Apply")
            .primary()
            .small()
            .on_click(move |window, cx| {
                apply.update(cx, |shell, cx| shell.look_theme_modal_apply(window, cx));
            });
        Some(
            Dialog::new("look-theme-modal")
                .title("Change Theme")
                .description(self.tour_theme_words().unwrap_or_else(|| {
                    "Your desktop previews the Theme you pick. Save keeps it.".to_owned()
                }))
                .width(width)
                .measured(card_area)
                .dismiss_on_scrim(true)
                .on_dismiss(move |window, cx| {
                    dismiss.update(cx, |shell, cx| shell.look_theme_modal_cancel(window, cx));
                })
                .child(
                    div()
                        .flex()
                        .when(!beside, |body| body.flex_col())
                        .gap(px(t.spacing.lg))
                        .border_t_1()
                        .border_color(t.colors.border_subtle)
                        .pt(px(t.spacing.md))
                        .child(grid)
                        .children(aside),
                )
                .action(div().flex_1())
                .action(cancel_button)
                .action(apply_button)
                .into_any_element(),
        )
    }

    /// The dialog a `Duplicate` of the Theme page opens once the copy is made: it says so and asks
    /// whether to use the copy now. `Use it` previews it (`Save` keeps
    /// it); `Not now`, Escape and a click outside leave it in the library.
    pub(crate) fn look_theme_copy_offer(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let offer = self.library.copy_offer.as_ref()?;
        let entity = cx.entity();
        let (later, dismiss, use_it) = (entity.clone(), entity.clone(), entity);
        Some(
            Dialog::new("look-theme-copy-offer")
                .title("Theme duplicated")
                .description(format!(
                    "“{}” is in your library. Use it now? Save keeps it.",
                    offer.name
                ))
                .width(COPY_OFFER_WIDTH)
                .dismiss_on_scrim(true)
                .on_dismiss(move |_, cx| {
                    dismiss.update(cx, |shell, cx| shell.library_dismiss_copy(cx));
                })
                .action(div().flex_1())
                .action(
                    Button::new("look-theme-copy-later", "Not now")
                        .small()
                        .on_click(move |_, cx| {
                            later.update(cx, |shell, cx| shell.library_dismiss_copy(cx));
                        }),
                )
                .action(
                    Button::new("look-theme-copy-use", "Use it")
                        .primary()
                        .small()
                        .on_click(move |_, cx| {
                            use_it.update(cx, |shell, cx| shell.library_use_copy(cx));
                        }),
                )
                .into_any_element(),
        )
    }
}

/// Reads the width the grid is painted at: a new one lays the cards out again.
fn width_probe(width: Rc<Cell<f32>>) -> impl IntoElement {
    gpui::canvas(
        move |area, window, _| {
            let now = f32::from(area.size.width);
            if (now - width.get()).abs() > 0.5 {
                width.set(now);
                window.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The right column: the Theme's desktop (the Library's miniature, large: the Bar, a popup and the
/// Dock, which are not all on screen now) over its `words`.
fn desktop_column(t: &Tokens, preview: &ThemePreview, words: gpui::Div) -> AnyElement {
    div()
        .flex_none()
        .w(px(DESKTOP))
        .flex()
        .flex_col()
        .gap(px(t.spacing.sm))
        .child(theme_mini(t, preview, None, DESKTOP, false))
        // A width of its own: without one the words are measured as if a hair wide, and the card
        // of the dialog grew out of the window (review of 18 Dec).
        .child(words.w(px(DESKTOP)).pt(px(t.spacing.xs)))
        .into_any_element()
}

/// The words of the Theme shown: its name, what the Library says of it, its author's description.
fn theme_words(t: &Tokens, card: &Card, description: Option<String>) -> gpui::Div {
    let c = t.colors;
    let mut byline: Vec<String> = card.byline.iter().cloned().collect();
    byline.extend(card.traits.iter().cloned());
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(t.spacing.sm))
        .child(
            div()
                .text_size(px(t.typography.title))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_strong)
                .child(SharedString::from(card.name.clone())),
        )
        .when(!byline.is_empty(), |column| {
            column.child(
                div()
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .child(SharedString::from(byline.join(" · "))),
            )
        })
        .children(description.map(|description| {
            div()
                .text_size(px(t.typography.body))
                .text_color(c.text)
                .child(SharedString::from(description))
        }))
}

#[cfg(test)]
mod tests {
    use super::{
        CARD_MIN, CARD_MIN_NARROW, DESKTOP, GAP, NARROW_GRID_MIN, RING, card_width, desktop_fits,
        narrow_grid_height,
    };

    #[test]
    fn the_cards_span_the_grid() {
        for least in [CARD_MIN, CARD_MIN_NARROW] {
            for width in [412., 430., 640., 700., 905.5, 1_200.] {
                let card = card_width(width, least) + RING;
                let columns = ((width + GAP) / (card + GAP)).floor();
                let filled = columns * card + (columns - 1.) * GAP;
                assert!(filled <= width, "{width}: {filled}");
                assert!(width - filled < columns + 1., "{width}: {filled}");
                assert!(card_width(width, least) >= least);
            }
        }
    }

    /// The desktop stands beside the cards only where the body holds it and one card (owner's ask
    /// of 18 Dec): the compact form (a 486 px window, 412 px of body) leaves it out, the full
    /// window keeps it.
    #[test]
    fn the_desktop_is_left_out_where_the_cards_would_be_cut() {
        let gap = 12.;
        // The body of the dialog: the window less the veil's margin (2 x 16), the card's padding
        // and border (2 x 21); the card asks 720 px up to a window of 837 px.
        let body = |window: f32| (window * 0.86).max(720.).min(window - 32.) - 42.;
        assert_eq!(body(486.), 412.);
        assert!(!desktop_fits(body(486.), gap));
        assert!(!desktop_fits(body(crate::frame::COMPACT_SIZE.0), gap));
        // The full window as it opens, and at its least (the sidebar and 520 px of page).
        assert!(desktop_fits(body(900.), gap));
        assert!(desktop_fits(
            body(crate::nav_mode::SIDEBAR_WIDTH + crate::layout::MIN_PAGE_SIZE.0),
            gap
        ));
        // The threshold itself: the desktop, the gap, one card in its ring.
        let least = DESKTOP + gap + CARD_MIN + RING;
        assert_eq!(least, 584.);
        assert!(desktop_fits(least, gap));
        assert!(!desktop_fits(least - 1., gap));
    }

    /// Without the desktop the compact form shows two columns of whole cards, and a body narrower
    /// than a card still gets a card of its own width.
    #[test]
    fn the_narrow_grid_holds_whole_cards() {
        let card = card_width(412., CARD_MIN_NARROW) + RING;
        assert!(2. * card + GAP <= 412.);
        assert!(card - RING >= CARD_MIN_NARROW);
        let alone = card_width(150., CARD_MIN_NARROW) + RING;
        assert!(alone <= 150., "{alone}");
        // The grid leaves the window the words and the actions.
        assert_eq!(narrow_grid_height(640.), 320.);
        assert_eq!(narrow_grid_height(300.), NARROW_GRID_MIN);
    }
}
