//! Measures of the Launcher, in logical pixels. The ones the Theme sets (`launcher.*`: the card
//! padding, the field, the divider, the titles of the sections, the lines and the tiles) come from
//! the [`Look`]; the rest, from the validated mockup,
//! is fixed here. Every block has a
//! fixed height, so that the card of the Flyout, which is the window itself, is sized exactly.

use gpui::{Bounds, Pixels, Point, point, px, size};

use super::model::{Body, Model, VISIBLE_ROWS};
use crate::popup_theme::launcher::Look;

/// The horizontal padding of the footer and of the message, which the Theme does not set yet.
pub const ROW_PAD: f32 = 12.;
/// "No results".
pub const MESSAGE: f32 = 56.;
/// The footer: its height, and the margin over it.
pub const FOOTER: f32 = 32.;
pub const FOOTER_GAP: f32 = 4.;
/// The question of a command that asks first.
pub const CONFIRM: f32 = 136.;
/// The top of the field, as a share of the height of the area it opens in.
pub const TOP_SHARE: f32 = 0.18;
/// Narrowest card.
pub const MIN_WIDTH: f32 = 280.;

/// Height of the field, the divider and the space under it: what is over the area under the rule.
fn head(look: &Look) -> f32 {
    look.field.height + look.divider.size + look.divider.gap
}

/// Height of the area under the rule.
pub fn body_height(model: &Model, look: &Look) -> f32 {
    match model.body() {
        Body::Nothing => 0.,
        Body::Tiles => {
            model.strips().len() as f32
                * (look.sections.height + look.tiles.height + look.tiles.gap)
        }
        Body::List => model.visible().len() as f32 * look.items.height,
        Body::NoResults => MESSAGE,
        Body::Confirm => CONFIRM,
    }
}

/// Height of what the card holds: the field, the rule and the area under it, the footer.
pub fn content_height(model: &Model, look: &Look) -> f32 {
    if model.body() == Body::Nothing {
        return look.field.height;
    }
    let footer = if model.footer().is_some() {
        FOOTER_GAP + FOOTER
    } else {
        0.
    };
    head(look) + body_height(model, look) + footer
}

/// Height of the window of the Flyout: the content, the padding of the card (top plus bottom) and
/// its borders, of which `border` is what the top and bottom ones take together.
pub fn flyout_height(model: &Model, look: &Look, border: f32) -> f32 {
    content_height(model, look) + look.frame.padding_vertical() + border
}

/// The tallest card: the field, six results and the footer. `border` is what the top and bottom
/// borders take together, as in [`flyout_height`].
pub fn flyout_max_height(look: &Look, border: f32) -> f32 {
    head(look)
        + VISIBLE_ROWS as f32 * look.items.height
        + FOOTER_GAP
        + FOOTER
        + look.frame.padding_vertical()
        + border
}

/// The width of the card: what was asked, in the work area of the screen.
pub fn flyout_width(requested: f32, work_width: f32) -> f32 {
    requested.min(work_width).max(MIN_WIDTH.min(work_width))
}

/// Where the card of the Flyout opens: centred on the work area of the screen, its top at
/// [`TOP_SHARE`] of the height of that area, and never lower than the tallest card allows.
pub fn flyout_origin(work: Bounds<Pixels>, width: f32, tallest: f32) -> Point<Pixels> {
    let (left, top) = (f32::from(work.origin.x), f32::from(work.origin.y));
    let (across, down) = (f32::from(work.size.width), f32::from(work.size.height));
    let x = left + ((across - width) / 2.).max(0.);
    let lowest = (top + down - tallest).max(top);
    let y = (top + (down * TOP_SHARE).round()).min(lowest);
    point(px(x), px(y))
}

/// The width of the content on the Overlay: what was asked, at most the content width the Theme
/// gives that surface, and at most what the screen leaves inside its two insets.
pub fn overlay_width(requested: f32, screen_width: f32, inset: f32, content_max: f32) -> f32 {
    requested
        .min(content_max)
        .min((screen_width - 2. * inset).max(MIN_WIDTH.min(screen_width)))
}

/// The top of the field on the Overlay, below the top of the screen. The Overlay holds its content
/// inside its inset; the field sits at the same share of the screen as in the Flyout.
pub fn overlay_top(screen_height: f32) -> f32 {
    (screen_height * TOP_SHARE).round()
}

/// The bounds of a card of `width` and `height` at `origin`.
pub fn card_bounds(origin: Point<Pixels>, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(origin, size(px(width), px(height)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_ipc::launcher::{Home, Item, ItemKind, QueryResult};

    fn app(n: usize) -> Item {
        Item {
            id: format!("1.{n}"),
            label: format!("Item {n}"),
            kind: ItemKind::Application,
            icon: None,
            confirm: false,
            favorite: false,
        }
    }

    /// The look the registry defaults give: the measures of the mockup.
    fn look() -> Look {
        crate::popup_theme::Theme::default().launcher
    }

    fn at_home(recent: usize, favorites: usize) -> Model {
        let mut model = Model::new();
        let token = model.begin_home();
        model.accept_home(
            token,
            Home {
                recent: (0..recent).map(app).collect(),
                favorites: (10..10 + favorites).map(app).collect(),
            },
        );
        model
    }

    fn found(count: usize) -> Model {
        let mut model = at_home(1, 1);
        let super::super::model::Typed::Query { seq, .. } = model.typed("a") else {
            panic!("a query");
        };
        model.accept_query(QueryResult {
            seq,
            results: (0..count).map(app).collect(),
            superseded: false,
        });
        model
    }

    #[test]
    fn the_empty_state_is_two_rows_of_tiles_and_has_no_footer() {
        let model = at_home(5, 5);
        assert_eq!(body_height(&model, &look()), 2. * 108.);
        // Field, rule with its margin, the two rows.
        assert_eq!(content_height(&model, &look()), 48. + 5. + 216.);
        assert_eq!(
            flyout_height(&model, &look(), 2.),
            48. + 5. + 216. + 2. * 9.
        );
        // Padding and borders that differ: the height takes top plus bottom of each.
        let mut tall = look();
        tall.frame.padding = [20., 3., 6., 3.];
        assert_eq!(flyout_height(&model, &tall, 5.), 48. + 5. + 216. + 26. + 5.);
    }

    #[test]
    fn a_row_with_nothing_in_it_takes_no_room_and_no_row_leaves_the_field_alone() {
        assert_eq!(body_height(&at_home(0, 3), &look()), 108.);
        let bare = at_home(0, 0);
        assert_eq!(content_height(&bare, &look()), 48.);
    }

    #[test]
    fn the_selection_brings_the_footer_and_its_height() {
        let mut model = at_home(5, 5);
        let without = content_height(&model, &look());
        model.press(super::super::model::Key::Down, false);
        assert_eq!(content_height(&model, &look()), without + 36.);
    }

    #[test]
    fn the_list_is_forty_pixels_a_result_up_to_six() {
        assert_eq!(body_height(&found(1), &look()), 40.);
        assert_eq!(body_height(&found(4), &look()), 160.);
        assert_eq!(body_height(&found(6), &look()), 240.);
        assert_eq!(body_height(&found(30), &look()), 240.);
        // The first result is selected: the footer is there.
        assert_eq!(content_height(&found(4), &look()), 48. + 5. + 160. + 36.);
    }

    #[test]
    fn no_results_is_one_short_line_without_a_footer() {
        let model = found(0);
        assert_eq!(body_height(&model, &look()), 56.);
        assert_eq!(content_height(&model, &look()), 48. + 5. + 56.);
    }

    #[test]
    fn the_tallest_card_is_the_field_six_results_and_the_footer() {
        assert_eq!(flyout_max_height(&look(), 2.), 48. + 5. + 240. + 36. + 18.);
        assert!(flyout_height(&found(30), &look(), 2.) <= flyout_max_height(&look(), 2.));
        assert!(flyout_height(&at_home(5, 5), &look(), 2.) <= flyout_max_height(&look(), 2.));
    }

    #[test]
    fn a_question_has_its_own_height() {
        let mut model = found(2);
        let mut item = app(0);
        item.confirm = true;
        model.ask(item);
        assert_eq!(body_height(&model, &look()), CONFIRM);
        assert_eq!(content_height(&model, &look()), 48. + 5. + CONFIRM + 36.);
    }

    fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn the_card_opens_centred_with_its_top_at_eighteen_percent_of_the_work_area() {
        let origin = flyout_origin(area(0., 0., 1280., 720.), 560., 345.);
        assert_eq!(f32::from(origin.x), 360.);
        assert_eq!(f32::from(origin.y), 130.);
        // A second screen to the right, with a taskbar at the top.
        let origin = flyout_origin(area(1920., 40., 1920., 1040.), 560., 345.);
        assert_eq!(f32::from(origin.x), 1920. + 680.);
        assert_eq!(f32::from(origin.y), 40. + 187.);
    }

    #[test]
    fn the_card_never_runs_off_the_bottom_of_a_short_screen() {
        let origin = flyout_origin(area(0., 0., 800., 400.), 560., 345.);
        assert_eq!(f32::from(origin.y), 55.);
        let tiny = flyout_origin(area(0., 0., 800., 300.), 560., 345.);
        assert_eq!(f32::from(tiny.y), 0.);
    }

    #[test]
    fn the_width_is_the_one_asked_within_the_work_area() {
        assert_eq!(flyout_width(560., 1280.), 560.);
        assert_eq!(flyout_width(960., 700.), 700.);
        assert_eq!(flyout_width(100., 1280.), MIN_WIDTH);
        // The width of the Launcher wins over the 420 of the Flyout surface: nothing here reads it.
        assert_eq!(flyout_width(560., 1920.), 560.);
    }

    #[test]
    fn on_the_overlay_the_content_keeps_inside_the_theme_insets_and_content_width() {
        assert_eq!(overlay_width(560., 1280., 32., 960.), 560.);
        assert_eq!(overlay_width(1200., 1280., 32., 960.), 960.);
        assert_eq!(overlay_width(1200., 1000., 32., 2400.), 936.);
        assert_eq!(overlay_top(720.), 130.);
    }
}
