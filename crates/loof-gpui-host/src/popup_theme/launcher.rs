//! The look of the Launcher (`launcher.*` of the Theme): its frame, its search field, the divider
//! under it, the titles of its sections, its items and its tiles. The popup slice carries these
//! tokens, so they are read with the rest of the popup Theme ([`super::Theme::from_style`]).
//!
//! The Launcher borrows the Flyout card, or the Overlay when it is fullscreen. Its frame follows
//! that surface until the Theme sets it: a frame token is read only if something above the registry
//! wrote it ([`Frame`]), so a Theme that never mentions the Launcher draws exactly what the popup
//! does. Every other measure and color has its own registry default, equal to what the view drew
//! before it was in the Theme.

use loof_registry::ids as id;
use loof_style::Rgba;

use super::{Surface, faded, rgba};
use crate::style_reader::Reader;

/// What the Theme sets for the surface of the Launcher. `None` follows the popup it borrows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Space between the border of the card and its content: top, right, bottom, left.
    pub padding: [f32; 4],
    /// The tint behind the Launcher.
    pub tint: Option<Rgba>,
    pub radius: Option<f32>,
    /// Width of the border on each side (top, right, bottom, left): a side follows the popup until the
    /// Theme writes it.
    pub border_width: [Option<f32>; 4],
    pub border: Option<Rgba>,
}

impl Frame {
    /// What the padding takes of the height of the card: its top and bottom sides.
    pub fn padding_vertical(&self) -> f32 {
        self.padding[0] + self.padding[2]
    }
}

/// The search field, and the magnifier before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    pub height: f32,
    pub padding: f32,
    pub gap: f32,
    pub text_size: f32,
    pub text: Rgba,
    pub placeholder: Rgba,
    pub caret: Rgba,
    pub selection: Rgba,
    pub icon_size: f32,
    pub icon: Rgba,
}

/// The line between the field and the list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    pub size: f32,
    pub gap: f32,
    pub inset: f32,
    pub color: Rgba,
}

/// The title of a section (Recent, Favorites).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sections {
    pub height: f32,
    pub padding: f32,
    pub gap: f32,
    pub text_size: f32,
    pub text: Rgba,
}

/// A line of results, and what a tile shares with it: the corners and the colors of its states.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Items {
    pub radius: f32,
    pub height: f32,
    pub padding: f32,
    pub gap: f32,
    pub icon_size: f32,
    pub text_size: f32,
    pub detail_size: f32,
    pub border_width: f32,
    pub title: Rgba,
    pub detail: Rgba,
    pub background: Rgba,
    pub hover: Rgba,
    pub selected_background: Rgba,
    pub selected_border: Rgba,
    pub selected_title: Rgba,
}

/// A tile of the grid shown before anything is typed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tiles {
    pub height: f32,
    pub padding: f32,
    pub gap: f32,
    pub icon_gap: f32,
    pub icon_size: f32,
    pub text_size: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub frame: Frame,
    pub field: Field,
    pub divider: Divider,
    pub sections: Sections,
    pub items: Items,
    pub tiles: Tiles,
}

impl Look {
    /// What the view drew before it was in the Theme, for a token the style lacks.
    pub(super) fn fallback() -> Self {
        let text = rgba(0xeceef2ff);
        let muted = rgba(0x8a8f9eff);
        let primary = rgba(0xb853caff);
        Self {
            frame: Frame {
                padding: [8.; 4],
                tint: None,
                radius: None,
                border_width: [None; 4],
                border: None,
            },
            field: Field {
                height: 48.,
                padding: 12.,
                gap: 12.,
                text_size: 16.,
                text,
                placeholder: muted,
                caret: text,
                selection: faded(primary, 0.4),
                icon_size: 16.,
                icon: muted,
            },
            divider: Divider {
                size: 1.,
                gap: 4.,
                inset: 4.,
                color: faded(text, 0.1),
            },
            sections: Sections {
                height: 32.,
                padding: 12.,
                gap: 4.,
                text_size: 10.,
                text: faded(muted, 0.72),
            },
            items: Items {
                radius: 8.,
                height: 40.,
                padding: 12.,
                gap: 12.,
                icon_size: 24.,
                text_size: 13.,
                detail_size: 11.,
                border_width: 1.,
                title: faded(text, 0.86),
                detail: faded(text, 0.86),
                background: Rgba::TRANSPARENT,
                hover: closer(rgba(0x14161cff), text),
                selected_background: faded(primary, 0.16),
                selected_border: faded(primary, 0.5),
                selected_title: text,
            },
            tiles: Tiles {
                height: 72.,
                padding: 4.,
                gap: 4.,
                icon_gap: 8.,
                icon_size: 32.,
                text_size: 11.,
            },
        }
    }

    /// The look the style resolves to; `base` for a token it lacks.
    pub(super) fn from_style(read: &Reader, base: Self) -> Self {
        let length = |token: &str, fallback: f32| read.length(token, fallback).max(0.);
        // A token of the frame counts only if a Theme wrote it: the registry default is the
        // Flyout's, and the Overlay (fullscreen) has its own.
        let written = |token: &str| read.written(token);
        Self {
            frame: Frame {
                padding: [
                    length(id::LAUNCHER_FRAME_PADDING_TOP, base.frame.padding[0]),
                    length(id::LAUNCHER_FRAME_PADDING_RIGHT, base.frame.padding[1]),
                    length(id::LAUNCHER_FRAME_PADDING_BOTTOM, base.frame.padding[2]),
                    length(id::LAUNCHER_FRAME_PADDING_LEFT, base.frame.padding[3]),
                ],
                tint: written(id::LAUNCHER_BACKGROUND_COLOR)
                    .then(|| read.color(id::LAUNCHER_BACKGROUND_COLOR, Rgba::TRANSPARENT)),
                radius: written(id::LAUNCHER_FRAME_RADIUS)
                    .then(|| length(id::LAUNCHER_FRAME_RADIUS, 0.)),
                border_width: [
                    id::LAUNCHER_FRAME_BORDER_WIDTH_TOP,
                    id::LAUNCHER_FRAME_BORDER_WIDTH_RIGHT,
                    id::LAUNCHER_FRAME_BORDER_WIDTH_BOTTOM,
                    id::LAUNCHER_FRAME_BORDER_WIDTH_LEFT,
                ]
                .map(|token| written(token).then(|| length(token, 0.))),
                border: written(id::LAUNCHER_FRAME_BORDER_COLOR)
                    .then(|| read.color(id::LAUNCHER_FRAME_BORDER_COLOR, Rgba::TRANSPARENT)),
            },
            field: Field {
                height: length(id::LAUNCHER_FIELD_HEIGHT, base.field.height),
                padding: length(id::LAUNCHER_FIELD_PADDING, base.field.padding),
                gap: length(id::LAUNCHER_FIELD_GAP, base.field.gap),
                text_size: length(id::LAUNCHER_FIELD_TEXT_SIZE, base.field.text_size),
                text: read.color(id::LAUNCHER_FIELD_TEXT_COLOR, base.field.text),
                placeholder: read
                    .color(id::LAUNCHER_FIELD_PLACEHOLDER_COLOR, base.field.placeholder),
                caret: read.color(id::LAUNCHER_FIELD_CARET_COLOR, base.field.caret),
                selection: read.color(id::LAUNCHER_FIELD_SELECTION_COLOR, base.field.selection),
                icon_size: length(id::LAUNCHER_FIELD_ICON_SIZE, base.field.icon_size),
                icon: read.color(id::LAUNCHER_FIELD_ICON_COLOR, base.field.icon),
            },
            divider: Divider {
                size: length(id::LAUNCHER_DIVIDER_SIZE, base.divider.size),
                gap: length(id::LAUNCHER_DIVIDER_GAP, base.divider.gap),
                inset: length(id::LAUNCHER_DIVIDER_INSET, base.divider.inset),
                color: read.color(id::LAUNCHER_DIVIDER_COLOR, base.divider.color),
            },
            sections: Sections {
                height: length(id::LAUNCHER_SECTIONS_HEIGHT, base.sections.height),
                padding: length(id::LAUNCHER_SECTIONS_PADDING, base.sections.padding),
                gap: length(id::LAUNCHER_SECTIONS_GAP, base.sections.gap),
                text_size: length(id::LAUNCHER_SECTIONS_TEXT_SIZE, base.sections.text_size),
                text: read.color(id::LAUNCHER_SECTIONS_TEXT_COLOR, base.sections.text),
            },
            items: Items {
                radius: length(id::LAUNCHER_ITEMS_RADIUS, base.items.radius),
                height: length(id::LAUNCHER_ITEMS_HEIGHT, base.items.height),
                padding: length(id::LAUNCHER_ITEMS_PADDING, base.items.padding),
                gap: length(id::LAUNCHER_ITEMS_GAP, base.items.gap),
                icon_size: length(id::LAUNCHER_ITEMS_ICON_SIZE, base.items.icon_size),
                text_size: length(id::LAUNCHER_ITEMS_TEXT_SIZE, base.items.text_size),
                detail_size: length(id::LAUNCHER_ITEMS_DETAIL_SIZE, base.items.detail_size),
                border_width: length(id::LAUNCHER_ITEMS_BORDER_WIDTH, base.items.border_width),
                title: read.color(id::LAUNCHER_ITEMS_TITLE_COLOR, base.items.title),
                detail: read.color(id::LAUNCHER_ITEMS_DETAIL_COLOR, base.items.detail),
                background: read.color(id::LAUNCHER_ITEMS_BACKGROUND_COLOR, base.items.background),
                hover: read.color(id::LAUNCHER_ITEMS_HOVER_BACKGROUND, base.items.hover),
                selected_background: read.color(
                    id::LAUNCHER_ITEMS_SELECTED_BACKGROUND,
                    base.items.selected_background,
                ),
                selected_border: read.color(
                    id::LAUNCHER_ITEMS_SELECTED_BORDER,
                    base.items.selected_border,
                ),
                selected_title: read.color(
                    id::LAUNCHER_ITEMS_SELECTED_TITLE_COLOR,
                    base.items.selected_title,
                ),
            },
            tiles: Tiles {
                height: length(id::LAUNCHER_TILES_HEIGHT, base.tiles.height),
                padding: length(id::LAUNCHER_TILES_PADDING, base.tiles.padding),
                gap: length(id::LAUNCHER_TILES_GAP, base.tiles.gap),
                icon_gap: length(id::LAUNCHER_TILES_ICON_GAP, base.tiles.icon_gap),
                icon_size: length(id::LAUNCHER_TILES_ICON_SIZE, base.tiles.icon_size),
                text_size: length(id::LAUNCHER_TILES_TEXT_SIZE, base.tiles.text_size),
            },
        }
    }

    /// The surface the Launcher is drawn on: `popup`, the one it borrows, with what the Theme sets
    /// for the Launcher laid over it.
    pub fn surface(&self, popup: &Surface) -> Surface {
        let frame = &self.frame;
        Surface {
            background: frame.tint.unwrap_or(popup.background),
            border_width: std::array::from_fn(|side| {
                frame.border_width[side].unwrap_or(popup.border_width[side])
            }),
            border: frame.border.unwrap_or(popup.border),
            radius: frame.radius.unwrap_or(popup.radius),
            ..*popup
        }
    }
}

/// `color-mix(item 90%, text)`: the fill of an item, a tenth of the way to the text color.
fn closer(item: Rgba, text: Rgba) -> Rgba {
    let lerp = |a: f32, b: f32| a + (b - a) * 0.1;
    Rgba::new(
        lerp(item.r, text.r),
        lerp(item.g, text.g),
        lerp(item.b, text.b),
        item.a,
    )
}

#[cfg(test)]
mod tests {
    use loof_style::{Declaration, Layer, Origin, Style, popup, resolve};

    use super::*;
    use crate::popup_theme::{Kind, Theme};

    /// The style as the core resolves it: the registry defaults, then a Theme that sets `theme`.
    fn style(theme: &[(&str, &str)]) -> Style {
        resolve(
            popup::tokens(),
            &[
                loof_style::derive::registry_layer(popup::tokens()),
                Layer {
                    origin: Origin::Theme,
                    declarations: theme
                        .iter()
                        .map(|(name, raw)| Declaration {
                            name: (*name).to_owned(),
                            raw: (*raw).to_owned(),
                        })
                        .collect(),
                },
            ],
        )
    }

    fn near(a: Rgba, b: Rgba) -> bool {
        [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
            .iter()
            .all(|(a, b)| (a - b).abs() < 1e-4)
    }

    /// An opaque color from its hex digits.
    fn hex(rgb: u32) -> Rgba {
        rgba((rgb << 8) | 0xff)
    }

    /// The defaults draw what `view.rs` and `layout.rs` drew before the Theme had a say: the
    /// measures of the mockup, and the colors the view derived from the popup Theme.
    #[test]
    fn the_defaults_are_what_the_view_drew_before_it_was_in_the_theme() {
        let theme = Theme::default();
        let look = theme.launcher;
        assert_eq!(look.frame.padding, [8.; 4]);
        assert_eq!(
            (look.field.height, look.field.padding, look.field.gap),
            (48., 12., 12.)
        );
        assert_eq!((look.field.text_size, look.field.icon_size), (16., 16.));
        assert_eq!(
            (look.divider.size, look.divider.gap, look.divider.inset),
            (1., 4., 4.)
        );
        assert_eq!(
            (
                look.sections.height,
                look.sections.padding,
                look.sections.gap
            ),
            (32., 12., 4.)
        );
        assert_eq!(look.sections.text_size, 10.);
        let items = look.items;
        assert_eq!(
            (items.height, items.padding, items.gap, items.icon_size),
            (40., 12., 12., 24.)
        );
        assert_eq!((items.text_size, items.detail_size), (13., 11.));
        assert_eq!(items.border_width, 1.);
        // The corners of the items are the Theme's roundness, as `popup_theme::radius()` was.
        assert_eq!(items.radius, theme.radius);
        let tiles = look.tiles;
        assert_eq!((tiles.height, tiles.padding, tiles.gap), (72., 4., 4.));
        assert_eq!(
            (tiles.icon_gap, tiles.icon_size, tiles.text_size),
            (8., 32., 11.)
        );

        // The colors, as `Ink::new` derived them.
        let same = |color: Rgba, expected: Rgba, what: &str| {
            assert!(near(color, expected), "{what}: {color:?} != {expected:?}");
        };
        same(look.field.text, theme.strong, "field text");
        same(look.field.placeholder, theme.muted, "placeholder");
        same(look.field.caret, theme.strong, "caret");
        same(look.field.selection, faded(theme.primary, 0.4), "selection");
        same(look.field.icon, theme.muted, "magnifier");
        same(look.divider.color, faded(theme.text, 0.1), "divider");
        same(
            look.sections.text,
            faded(theme.muted, 0.72),
            "section title",
        );
        same(items.title, faded(theme.text, 0.86), "title");
        same(items.detail, faded(theme.text, 0.86), "detail");
        same(items.background, Rgba::TRANSPARENT, "rest");
        same(items.hover, closer(theme.flyout.item, theme.text), "hover");
        same(
            items.selected_background,
            faded(theme.primary, 0.16),
            "selected",
        );
        same(
            items.selected_border,
            faded(theme.primary, 0.5),
            "selection outline",
        );
        same(items.selected_title, theme.strong, "selected title");
    }

    /// Without a Theme that mentions it, the Launcher is drawn on exactly the surface of the popup
    /// it borrows: no value of the frame is "written", whichever popup that is.
    #[test]
    fn the_frame_follows_the_popup_until_a_theme_sets_it() {
        let theme = Theme::default();
        let frame = theme.launcher.frame;
        assert_eq!(
            (frame.tint, frame.radius, frame.border_width, frame.border),
            (None, None, [None; 4], None)
        );
        for kind in [Kind::Flyout, Kind::Overlay] {
            assert_eq!(theme.launcher_surface(kind), *theme.surface(kind));
        }
        // A Theme that restyles the popups moves the Launcher with them.
        let moved = Theme::from_style(&style(&[
            ("--flyout-radius", "30px"),
            ("--overlay-background-color", "#102030"),
        ]));
        assert_eq!(moved.launcher_surface(Kind::Flyout).radius, 30.);
        assert!(near(
            moved.launcher_surface(Kind::Overlay).background,
            moved.surface(Kind::Overlay).background
        ));
        assert_eq!(
            moved.launcher_surface(Kind::Overlay),
            *moved.surface(Kind::Overlay)
        );
    }

    #[test]
    fn a_theme_sets_the_frame_of_the_launcher_without_touching_the_popups() {
        let theme = Theme::from_style(&style(&[
            ("launcher.frame.radius", "4px"),
            ("launcher.frame.border.width.top", "3px"),
            ("launcher.frame.border.width.right", "3px"),
            ("launcher.frame.border.width.bottom", "3px"),
            ("launcher.frame.border.width.left", "3px"),
            ("launcher.frame.border.color", "#405060"),
            ("launcher.background.color", "#102030"),
            ("launcher.frame.padding.top", "20px"),
            ("launcher.frame.padding.right", "20px"),
            ("launcher.frame.padding.bottom", "20px"),
            ("launcher.frame.padding.left", "20px"),
        ]));
        let flyout = *theme.surface(Kind::Flyout);
        let on = theme.launcher_surface(Kind::Flyout);
        assert_eq!((on.radius, on.border_width), (4., [3.; 4]));
        assert!(near(on.border, hex(0x405060)));
        // The tint is the Theme's, as is.
        assert!(near(on.background, hex(0x102030)));
        assert_eq!(on.material, flyout.material);
        assert_eq!(theme.launcher.frame.padding, [20.; 4]);
        // The popups keep theirs; on the Overlay the Launcher takes the same, over the veil.
        let default = Theme::default();
        assert_eq!(flyout.radius, default.flyout.radius);
        assert_eq!(theme.overlay, default.overlay);
        let fullscreen = theme.launcher_surface(Kind::Overlay);
        assert_eq!(fullscreen.radius, 4.);
    }

    #[test]
    fn a_theme_sets_the_field_the_sections_the_items_and_the_tiles() {
        let theme = Theme::from_style(&style(&[
            ("launcher.field.height", "60px"),
            ("launcher.field.text-size", "20px"),
            ("launcher.field.text-color", "#102030"),
            ("launcher.divider.size", "2px"),
            ("launcher.sections.height", "40px"),
            ("launcher.sections.text-color", "#203040"),
            ("launcher.items.height", "52px"),
            ("launcher.items.radius", "2px"),
            ("launcher.items.icon-size", "32px"),
            ("launcher.items.hover-background", "#304050"),
            ("launcher.items.selected-border", "#405060"),
            ("launcher.tiles.height", "90px"),
            ("launcher.tiles.icon-size", "48px"),
        ]));
        let look = theme.launcher;
        assert_eq!((look.field.height, look.field.text_size), (60., 20.));
        assert!(near(look.field.text, hex(0x102030)));
        assert_eq!((look.divider.size, look.sections.height), (2., 40.));
        assert!(near(look.sections.text, hex(0x203040)));
        assert_eq!(
            (look.items.height, look.items.radius, look.items.icon_size),
            (52., 2., 32.)
        );
        assert!(near(look.items.hover, hex(0x304050)));
        assert!(near(look.items.selected_border, hex(0x405060)));
        assert_eq!((look.tiles.height, look.tiles.icon_size), (90., 48.));
        // What is not named keeps its default.
        assert_eq!(look.items.padding, 12.);
        assert_eq!(look.tiles.gap, 4.);
        assert_eq!(look.field.padding, 12.);
    }
}
