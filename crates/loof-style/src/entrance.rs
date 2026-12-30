//! Entrance of the Bar and the Dock when the shell starts: the "Cascade". The plate of the surface
//! fades in while it slides from its edge, then its items appear one after the other, each icon
//! scaling up with a small overshoot and each text fading in while rising a few pixels. The exit
//! replays the same instants backwards in a shorter time and never overshoots.
//!
//! The values are brand constants decided on the mockup, at its tempo of 1.7 (1190 ms for
//! seven items: the owner wanted time to see the shell compose itself).
//! Every function is a pure function of time.
//! Under reduced motion callers use [`PlatePose::REST`] and [`ItemPose::REST`] at once and never
//! play the entrance.

use crate::easing::CubicBezier;

/// Duration of the plate's slide, in milliseconds.
pub const PLATE_MS: f32 = 476.;
/// Duration of the plate's fade.
pub const PLATE_FADE_MS: f32 = 272.;
/// Share of the travel the plate covers from the edge.
pub const PLATE_TRAVEL: f32 = 0.5;
/// Start of the first item.
pub const FIRST_MS: f32 = 204.;
/// Gap between two items.
pub const STAGGER_MS: f32 = 68.;
/// Window the gaps are capped to: beyond eight items the gap tightens.
pub const STAGGER_WINDOW_MS: f32 = 476.;
/// Duration of an icon's scale.
pub const ITEM_MS: f32 = 578.;
/// Duration of an item's fade when entering.
pub const ITEM_FADE_MS: f32 = 204.;
/// Scale an icon starts from.
pub const SCALE_FROM: f32 = 0.5;
/// Duration of a text's rise.
pub const TEXT_MS: f32 = 374.;
/// How far below its resting place a text starts, in logical pixels.
pub const TEXT_RISE_PX: f32 = 4.;
/// The exit lasts this share of the entrance.
pub const EXIT_RATIO: f32 = 0.6;
/// Pause between the work-area pass and the entrance.
pub const BAND_SETTLE_MS: f32 = 80.;

/// Whether the surface comes in or goes out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Enter,
    Leave,
}

/// What an item is: an icon scales, a text rises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Icon,
    Text,
}

/// Pose of the plate of a surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlatePose {
    pub opacity: f32,
    /// Distance in pixels from the resting place, toward the edge the surface comes from. Always
    /// positive: the caller picks the sign and the axis.
    pub offset: f32,
}

impl PlatePose {
    pub const REST: Self = Self {
        opacity: 1.,
        offset: 0.,
    };
    pub const HIDDEN: Self = Self {
        opacity: 0.,
        offset: 0.,
    };
}

/// Pose of one item of a surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemPose {
    pub opacity: f32,
    pub scale: f32,
    /// Distance in pixels below the resting place.
    pub rise: f32,
}

impl ItemPose {
    pub const REST: Self = Self {
        opacity: 1.,
        scale: 1.,
        rise: 0.,
    };
    pub const HIDDEN: Self = Self {
        opacity: 0.,
        scale: 1.,
        rise: 0.,
    };
}

/// Gap between two items for a surface of `count` items.
pub fn stagger_ms(count: usize) -> f32 {
    if count <= 1 {
        0.
    } else {
        STAGGER_MS.min(STAGGER_WINDOW_MS / (count - 1) as f32)
    }
}

/// Duration of the whole entrance. A surface without item still plays its plate.
pub fn total_ms(count: usize) -> f32 {
    if count == 0 {
        return PLATE_MS;
    }
    FIRST_MS + count.saturating_sub(1) as f32 * stagger_ms(count) + ITEM_MS
}

/// Duration of the exit.
pub fn exit_ms(count: usize) -> f32 {
    EXIT_RATIO * total_ms(count)
}

/// Local time of a surface given the time `elapsed` since its start. `None` once an exit is over.
/// Entering, a negative time means it has not started. Leaving, a surface that has not started
/// leaving is still fully shown, and the exit replays the entrance backwards.
pub fn local_ms(elapsed: f32, direction: Direction, count: usize) -> Option<f32> {
    match direction {
        Direction::Enter => Some(elapsed),
        Direction::Leave => {
            let total = total_ms(count);
            let exit = exit_ms(count);
            if elapsed < 0. {
                Some(total)
            } else if elapsed >= exit {
                None
            } else {
                Some(total * (1. - elapsed / exit))
            }
        }
    }
}

fn unit(x: f32) -> f32 {
    x.clamp(0., 1.)
}

/// Pose of the plate at local time `u`. `travel` is the full distance from the edge.
pub fn plate(u: f32, travel: f32) -> PlatePose {
    if u < 0. {
        return PlatePose::HIDDEN;
    }
    PlatePose {
        opacity: CubicBezier::EMPHASIZED.ease(unit(u / PLATE_FADE_MS)),
        offset: travel * PLATE_TRAVEL * (1. - CubicBezier::EMPHASIZED.ease(unit(u / PLATE_MS))),
    }
}

/// Pose of item `index` of `count` at local time `u`.
pub fn item(u: f32, index: usize, count: usize, kind: ItemKind, direction: Direction) -> ItemPose {
    let ui = u - FIRST_MS - index as f32 * stagger_ms(count);
    if ui < 0. {
        return ItemPose::HIDDEN;
    }
    let leaving = direction == Direction::Leave;
    let fade = if leaving { ITEM_MS } else { ITEM_FADE_MS };
    let opacity = CubicBezier::EMPHASIZED.ease(unit(ui / fade));
    match kind {
        ItemKind::Text => ItemPose {
            opacity,
            scale: 1.,
            rise: TEXT_RISE_PX * (1. - CubicBezier::EMPHASIZED.ease(unit(ui / TEXT_MS))),
        },
        ItemKind::Icon => {
            let curve = if leaving {
                CubicBezier::EMPHASIZED
            } else {
                CubicBezier::POP
            };
            ItemPose {
                opacity,
                scale: SCALE_FROM + (1. - SCALE_FROM) * curve.ease(unit(ui / ITEM_MS)),
                rise: 0.,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn the_plate_is_hidden_before_the_entrance_starts() {
        assert_eq!(plate(-1., 40.), PlatePose::HIDDEN);
    }

    #[test]
    fn the_plate_is_opaque_once_its_fade_is_over() {
        assert!(close(plate(PLATE_FADE_MS, 40.).opacity, 1.));
    }

    #[test]
    fn the_plate_starts_half_the_travel_away_and_settles_at_rest() {
        assert!(close(plate(0., 80.).offset, 40.));
        assert!(close(plate(PLATE_MS, 80.).offset, 0.));
        assert!(plate(PLATE_MS / 2., 80.).offset >= 0.);
    }

    #[test]
    fn the_stagger_is_whole_up_to_eight_items() {
        for count in 2..=8 {
            assert!(close(stagger_ms(count), STAGGER_MS), "count {count}");
        }
        assert_eq!(stagger_ms(0), 0.);
        assert_eq!(stagger_ms(1), 0.);
    }

    #[test]
    fn the_stagger_tightens_beyond_eight_items() {
        assert!(close(stagger_ms(12), STAGGER_WINDOW_MS / 11.));
        assert!(close(stagger_ms(20), STAGGER_WINDOW_MS / 19.));
    }

    #[test]
    fn the_total_follows_the_item_count() {
        assert!(close(total_ms(7), 1190.));
        assert!(close(total_ms(12), 1258.));
        assert!(close(total_ms(20), 1258.));
        assert!(close(total_ms(0), PLATE_MS));
    }

    #[test]
    fn the_exit_lasts_sixty_percent_of_the_entrance() {
        assert!(close(exit_ms(7), 714.));
    }

    #[test]
    fn each_item_starts_one_stagger_after_the_previous_one() {
        let count = 12;
        for index in 0..count {
            let start = FIRST_MS + index as f32 * stagger_ms(count);
            let before = item(start - 0.5, index, count, ItemKind::Icon, Direction::Enter);
            let after = item(start + 5., index, count, ItemKind::Icon, Direction::Enter);
            assert_eq!(before, ItemPose::HIDDEN, "index {index}");
            assert!(after.opacity > 0., "index {index}");
        }
    }

    #[test]
    fn an_entering_icon_overshoots_then_settles_at_one() {
        let peak = (1..ITEM_MS as i32)
            .map(|ms| item(FIRST_MS + ms as f32, 0, 5, ItemKind::Icon, Direction::Enter).scale)
            .fold(0., f32::max);
        assert!(peak > 1.);
        let end = item(FIRST_MS + ITEM_MS, 0, 5, ItemKind::Icon, Direction::Enter);
        assert!(close(end.scale, 1.));
    }

    #[test]
    fn a_leaving_icon_never_exceeds_one() {
        let mut u = 0.;
        while u <= total_ms(5) {
            for index in 0..5 {
                let pose = item(u, index, 5, ItemKind::Icon, Direction::Leave);
                assert!(pose.scale <= 1. + 1e-4, "u {u} index {index}");
                assert!(pose.opacity <= 1. + 1e-4, "u {u} index {index}");
            }
            u += 5.;
        }
    }

    #[test]
    fn a_text_never_scales_and_rises_from_its_offset_to_rest() {
        let start = item(FIRST_MS, 0, 3, ItemKind::Text, Direction::Enter);
        assert!(close(start.rise, TEXT_RISE_PX));
        let end = item(FIRST_MS + TEXT_MS, 0, 3, ItemKind::Text, Direction::Enter);
        assert!(close(end.rise, 0.));
        let mut u = 0.;
        while u <= total_ms(3) {
            assert_eq!(
                item(u, 0, 3, ItemKind::Text, Direction::Enter).scale,
                1.,
                "u {u}"
            );
            u += 5.;
        }
    }

    #[test]
    fn an_entering_local_time_is_the_elapsed_time() {
        assert_eq!(local_ms(-30., Direction::Enter, 7), Some(-30.));
        assert_eq!(local_ms(120., Direction::Enter, 7), Some(120.));
    }

    #[test]
    fn a_leaving_surface_that_has_not_started_is_fully_shown() {
        assert_eq!(local_ms(-1., Direction::Leave, 7), Some(total_ms(7)));
    }

    #[test]
    fn a_leaving_local_time_runs_from_the_total_down_to_gone() {
        let count = 7;
        assert!(close(
            local_ms(0., Direction::Leave, count).unwrap(),
            total_ms(count)
        ));
        assert_eq!(local_ms(exit_ms(count), Direction::Leave, count), None);
        let mut previous = f32::MAX;
        let mut elapsed = 0.;
        while elapsed < exit_ms(count) {
            let local = local_ms(elapsed, Direction::Leave, count).unwrap();
            assert!(local < previous, "elapsed {elapsed}");
            previous = local;
            elapsed += 5.;
        }
    }

    #[test]
    fn every_pose_is_at_rest_once_the_entrance_is_over() {
        for count in [1, 3, 7, 12, 20] {
            let u = total_ms(count);
            let plate = plate(u, 80.);
            assert!(
                close(plate.opacity, 1.) && close(plate.offset, 0.),
                "plate {count}"
            );
            for index in 0..count {
                for kind in [ItemKind::Icon, ItemKind::Text] {
                    let pose = item(u, index, count, kind, Direction::Enter);
                    assert!(
                        close(pose.opacity, 1.) && close(pose.scale, 1.) && close(pose.rise, 0.),
                        "count {count} index {index} {kind:?}: {pose:?}"
                    );
                }
            }
        }
    }
}
