//! Grid of illustrated choices: a single choice among options that are recognized **by eye**
//! (a brand, a surface, an alignment), each shown by a tile — its image, its label
//! below, its description in a tooltip. The tiles wrap when
//! the width runs short.
//!
//! A tile's image is a multicolor SVG drawing ([`Picture`]), rasterized at the window's scale
//! by [`crate::svg_image`]; without a drawing, a kit icon, or the label alone.
//!
//! Two forms:
//!
//! - **tile**: the image above the label, fixed width ([`TILE_WIDTH`]) — for drawings that
//!   must stay large (the Artwork brands);
//! - **compact** ([`IconGrid::compact`]): a one-line chip ([`COMPACT_HEIGHT`]), small drawing
//!   to the left of the label, label width (never wrapping), the "default" mention
//!   as a badge on the same line.
//!
//! Look: that of the choice cards ([`crate::choice_cards::card_looks`]) — selection background
//! and border —, plus a check mark in the corner of a chosen tile. A compact chip has no check mark
//! (like a segmented control): its width, as tight as possible, never depends on the selection.
//!
//! Keyboard: a single Tab stop (the chosen tile), arrows to choose the neighboring tile (the
//! focus follows it), Home/End, Enter and Space choose the focused tile.
//!
//! A view that shows what a tile stands for elsewhere (an edge of the desktop) hears the pointer
//! come and go with [`IconGrid::on_hover`].

use std::rc::Rc;

use gpui::{
    App, ElementId, FontWeight, IntoElement, RenderOnce, SharedString, Window, div, img,
    prelude::*, px,
};

use crate::choice_cards::{OnSelect, card_looks};
use crate::icons::{Icon, icon};
use crate::interaction::{Axis, ControlState, event_is_activation, stateful};
use crate::roving;
use crate::svg_image::svg_image;
use crate::tokens::tokens;
use crate::tooltip::tooltip_text;

/// Width of a tile, in px, the same in all the grids: four tiles and their gaps
/// (344 px) fit in the control column of a setting row (380 px) beside its
/// reset icon button (26 px).
pub const TILE_WIDTH: f32 = 80.;

/// Height of a compact chip, in px.
pub const COMPACT_HEIGHT: f32 = 34.;

/// Height of a compact chip's drawing, in px (its width follows the drawing's proportions).
pub const COMPACT_PICTURE_HEIGHT: f32 = 18.;

/// Gap between two tiles, in px.
pub const TILE_GAP: f32 = 8.;

/// Width of a row of `tiles` tiles of width [`TILE_WIDTH`], gaps included.
pub fn row_width(tiles: usize) -> f32 {
    let count = tiles as f32;
    count * TILE_WIDTH + (count - 1.).max(0.) * TILE_GAP
}

/// SVG drawing of a tile: `body` in `view_box`, shown at `width` × `height` logical px.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub body: SharedString,
    pub view_box: SharedString,
    pub width: f32,
    pub height: f32,
}

impl Picture {
    pub fn new(
        body: impl Into<SharedString>,
        view_box: impl Into<SharedString>,
        width: f32,
        height: f32,
    ) -> Self {
        Self {
            body: body.into(),
            view_box: view_box.into(),
            width,
            height,
        }
    }
}

/// An option of the grid.
#[derive(Clone, Debug, PartialEq)]
pub struct IconChoice {
    pub id: SharedString,
    pub label: SharedString,
    /// Sentence of the tooltip; by default, the tooltip repeats the label (cut off in the tile).
    pub description: Option<SharedString>,
    /// Discreet mention under the label ("default").
    pub note: Option<SharedString>,
    pub picture: Option<Picture>,
    pub icon: Option<Icon>,
    pub disabled: bool,
}

impl IconChoice {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            description: None,
            note: None,
            picture: None,
            icon: None,
            disabled: false,
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn picture(mut self, picture: Picture) -> Self {
        self.picture = Some(picture);
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The tooltip text: the description, otherwise the label.
    pub fn tooltip(&self) -> SharedString {
        self.description
            .clone()
            .unwrap_or_else(|| self.label.clone())
    }
}

/// Size of a drawing in a compact chip: [`COMPACT_PICTURE_HEIGHT`] high, proportions
/// kept.
pub fn compact_size(picture: &Picture) -> (f32, f32) {
    let ratio = if picture.height > 0. {
        picture.width / picture.height
    } else {
        1.
    };
    (COMPACT_PICTURE_HEIGHT * ratio, COMPACT_PICTURE_HEIGHT)
}

/// Index of the option with identifier `selected`.
pub fn selected_index(choices: &[IconChoice], selected: Option<&SharedString>) -> Option<usize> {
    let selected = selected?;
    choices.iter().position(|choice| &choice.id == selected)
}

#[derive(IntoElement)]
pub struct IconGrid {
    id: ElementId,
    choices: Vec<IconChoice>,
    selected: Option<SharedString>,
    tile_width: f32,
    compact: bool,
    bare: bool,
    end: bool,
    disabled: bool,
    error: bool,
    preview: Option<(ControlState, usize)>,
    on_select: Option<OnSelect>,
    on_hover: Option<OnHover>,
}

/// Called with the id of a tile and whether the pointer is over it now.
type OnHover = Rc<dyn Fn(&SharedString, bool, &mut Window, &mut App)>;

impl IconGrid {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            choices: Vec::new(),
            selected: None,
            tile_width: TILE_WIDTH,
            compact: false,
            bare: false,
            end: false,
            disabled: false,
            error: false,
            preview: None,
            on_select: None,
            on_hover: None,
        }
    }

    pub fn choice(mut self, choice: IconChoice) -> Self {
        self.choices.push(choice);
        self
    }

    pub fn choices(mut self, choices: impl IntoIterator<Item = IconChoice>) -> Self {
        self.choices.extend(choices);
        self
    }

    pub fn selected(mut self, id: impl Into<SharedString>) -> Self {
        self.selected = Some(id.into());
        self
    }

    /// Width of each tile, in px ([`TILE_WIDTH`] by default).
    pub fn tile_width(mut self, width: f32) -> Self {
        self.tile_width = width;
        self
    }

    /// Compact chips with their drawing alone, the label in the tooltip: for choices a drawing says
    /// without a doubt, such as an edge of the screen.
    pub fn bare(mut self, bare: bool) -> Self {
        self.bare = bare;
        self
    }

    /// One-line compact chips instead of tiles (see the module doc).
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// Lays the tiles out from the right (control column of a setting row).
    pub fn end(mut self, end: bool) -> Self {
        self.end = end;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// No valid choice (missing value): red frames.
    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    /// Freezes a state: hover and focus apply to the tile `index`, disabled and error to the
    /// group.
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

    /// The pointer enters or leaves a tile: `handler` gets its id and `true` or `false`.
    pub fn on_hover(
        mut self,
        handler: impl Fn(&SharedString, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IconGrid {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let scale = window.scale_factor();
        let active = selected_index(&self.choices, self.selected.as_ref());
        let handles = roving::handles(
            (self.id.clone(), "focus"),
            self.choices.len(),
            active,
            window,
            cx,
        );
        let enabled: Vec<bool> = self
            .choices
            .iter()
            .map(|choice| !choice.disabled && !self.disabled)
            .collect();
        let ids: Rc<Vec<SharedString>> = Rc::new(
            self.choices
                .iter()
                .map(|choice| choice.id.clone())
                .collect(),
        );
        let mut grid = div()
            .id(self.id.clone())
            .w_full()
            .flex()
            .when(!self.bare, |grid| grid.flex_wrap())
            .when(self.end, |grid| grid.justify_end())
            .gap(px(TILE_GAP));
        for (index, choice) in self.choices.into_iter().enumerate() {
            let selected = active == Some(index);
            let forced = match self.preview {
                Some((state @ (ControlState::Hover | ControlState::Focus), at)) => {
                    (at == index).then_some(state)
                }
                Some((state, _)) => Some(state),
                None => None,
            };
            let style = card_looks(selected, &t).style(
                self.disabled || choice.disabled,
                self.error,
                forced,
            );
            let live = enabled[index] && style.state != ControlState::Disabled;
            let tooltip = choice.tooltip();
            let mut tile = div()
                .id((self.id.clone(), index.to_string()))
                .track_focus(&handles[index])
                .relative()
                .flex_none()
                .flex()
                .border_1()
                .rounded(px(t.radii.md))
                .tooltip(tooltip_text(tooltip));
            tile = if self.compact {
                tile.h(px(COMPACT_HEIGHT))
                    .items_center()
                    .gap(px(7.))
                    .px(px(if self.bare { 6. } else { 10. }))
            } else {
                tile.w(px(self.tile_width))
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .pt(px(12.))
                    .pb(px(10.))
            };
            tile = if live {
                tile.cursor_pointer()
            } else {
                tile.cursor_not_allowed()
            };
            tile = stateful(tile, &style);
            if let Some(handler) = self.on_hover.clone() {
                let id = choice.id.clone();
                tile = tile.on_hover(move |hovered, window, cx| handler(&id, *hovered, window, cx));
            }
            if live && let Some(handler) = self.on_select.clone() {
                let id = choice.id.clone();
                let key_id = id.clone();
                let key_handler = handler.clone();
                let ids = ids.clone();
                let enabled = enabled.clone();
                let handles = handles.clone();
                tile = tile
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
                            Axis::Both,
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
            let icon_color = if selected {
                t.colors.accent_text
            } else {
                t.colors.text_muted
            };
            let picture = match (choice.picture, choice.icon) {
                (Some(picture), _) => {
                    let (width, height) = if self.compact {
                        compact_size(&picture)
                    } else {
                        (picture.width, picture.height)
                    };
                    Some(
                        img(svg_image(
                            &picture.body,
                            &picture.view_box,
                            width,
                            height,
                            scale,
                        ))
                        .w(px(width))
                        .h(px(height))
                        .into_any_element(),
                    )
                }
                (None, Some(which)) => Some(
                    icon(
                        which,
                        px(if self.compact {
                            COMPACT_PICTURE_HEIGHT
                        } else {
                            24.
                        }),
                    )
                    .text_color(icon_color)
                    .into_any_element(),
                ),
                (None, None) => None,
            };
            let check = icon(Icon::Check, px(14.)).text_color(t.colors.accent_text);
            if self.compact && self.bare {
                tile = tile.children(picture);
            } else if self.compact {
                // Same weight chosen or not: the chip's width does not move.
                tile = tile
                    .children(picture)
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(px(t.typography.small))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(style.base.text)
                            .child(choice.label),
                    )
                    .when_some(choice.note, |tile, note| {
                        tile.child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_size(px(t.typography.caption))
                                .text_color(t.colors.text_muted)
                                .child(note),
                        )
                    });
            } else {
                tile = tile
                    .when(selected, |tile| {
                        // The dropdown list's check mark, in the corner.
                        tile.child(div().absolute().top(px(5.)).right(px(5.)).child(check))
                    })
                    .children(picture.map(|picture| {
                        div()
                            .h(px(44.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(picture)
                    }))
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(t.typography.small))
                            .line_height(px(16.))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(style.base.text)
                            .child(choice.label),
                    )
                    .when_some(choice.note, |tile, note| {
                        tile.child(
                            div()
                                .text_size(px(t.typography.caption))
                                .line_height(px(14.))
                                .text_color(t.colors.text_muted)
                                .child(note),
                        )
                    });
            }
            grid = grid.child(tile);
        }
        grid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_index_matches_on_id() {
        let choices = vec![IconChoice::new("a", "A"), IconChoice::new("b", "B")];
        assert_eq!(selected_index(&choices, Some(&"b".into())), Some(1));
        assert_eq!(selected_index(&choices, Some(&"zz".into())), None);
        assert_eq!(selected_index(&choices, None), None);
    }

    #[test]
    fn the_tooltip_falls_back_to_the_label() {
        let bare = IconChoice::new("power", "Power");
        assert_eq!(bare.tooltip().as_ref(), "Power");
        let described = bare.description("Classic power symbol");
        assert_eq!(described.tooltip().as_ref(), "Classic power symbol");
    }

    #[test]
    fn a_compact_picture_keeps_its_proportions() {
        let sketch = Picture::new("", "0 0 48 32", 48., 32.);
        assert_eq!(compact_size(&sketch), (27., COMPACT_PICTURE_HEIGHT));
        let glyph = Picture::new("", "0 0 24 24", 30., 30.);
        assert_eq!(
            compact_size(&glyph),
            (COMPACT_PICTURE_HEIGHT, COMPACT_PICTURE_HEIGHT)
        );
        const { assert!(COMPACT_HEIGHT < 40.) };
    }

    #[test]
    fn a_row_counts_its_gaps() {
        assert_eq!(row_width(0), 0.);
        assert_eq!(row_width(1), TILE_WIDTH);
        assert_eq!(row_width(3), 3. * TILE_WIDTH + 2. * TILE_GAP);
        // Four tiles fit in the control column (380 px) with the icon button (26 px).
        assert!(row_width(4) + TILE_GAP + 26. <= 380.);
    }
}
