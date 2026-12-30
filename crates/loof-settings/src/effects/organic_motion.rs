//! The page of the Effect Dock organic motion (`gloof-dock-organic-motion`): how its
//! parameters are grouped.
//!
//! The Effect was two, Dock magnification (the wave of the icons around the pointer) and Dock
//! organic drag (the way an icon moves while it is dragged), until they were merged. The page has
//! two groups, Magnification and Drag: the choice of each leads its group, what belongs to it hangs
//! under the choice ([`blocks`]), and only while the choice is not `none` (dependencies
//! appear only when active), as the Focus follow of Dock app response does. The scale of
//! the wave and its influence hang under Magnification, and after them the background that follows
//! the magnified icons, a switch with its two settings under it while it is on; the eleven
//! settings of the drag (the lift,
//! the rise, the spring, the momentum, the tilt, the relax and neighbour durations and the three of
//! the grouping gesture) under Drag.

use loof_settings_model::effects::{Assignment, EffectInfo};

use super::app_response::Block;

/// The identifier of the Effect.
pub const EFFECT: &str = "gloof-dock-organic-motion";

/// The settings of the wave under the pointer, in the order of the page.
pub const MAGNIFICATION_SETTINGS: [&str; 2] = ["magnification_scale", "influence"];

/// The background that follows the magnified icons: the switch, then what applies while it is on.
pub const EDGE_SETTINGS: [&str; 3] = ["edge_follow", "edge_margin", "edge_smoothness"];

/// The settings of the drag, in the order of the page.
pub const DRAG_SETTINGS: [&str; 11] = [
    "pickup_scale",
    "rise",
    "spring",
    "momentum",
    "tilt",
    "tilt_limit",
    "relax_duration_ms",
    "neighbor_pop_duration_ms",
    "group_dwell_ms",
    "group_container_scale",
    "group_duration_ms",
];

/// The parameters this layout knows. Any other parameter of the Effect (a later version of its
/// manifest) is shown after the groups, as in any Effect.
pub const KNOWN: [&str; 18] = [
    "magnification",
    "magnification_scale",
    "influence",
    "edge_follow",
    "edge_margin",
    "edge_smoothness",
    "drag",
    "pickup_scale",
    "rise",
    "spring",
    "momentum",
    "tilt",
    "tilt_limit",
    "relax_duration_ms",
    "neighbor_pop_duration_ms",
    "group_dwell_ms",
    "group_container_scale",
    "group_duration_ms",
];

/// The groups of the page for the choices made (`magnification`: `wave` or `none`, `drag`: `organic`
/// or `none`). The settings of a group whose choice is `none` are left out, the background that
/// follows the icons with them: there is no wave to follow.
pub fn blocks(magnification: &str, drag: &str) -> Vec<Block> {
    let mut wave = vec!["magnification"];
    if magnification != "none" {
        wave.extend(MAGNIFICATION_SETTINGS);
    }
    let mut dragging = vec!["drag"];
    if drag != "none" {
        dragging.extend(DRAG_SETTINGS);
    }
    let led = |params| Block {
        title: None,
        help: None,
        params,
        dependents: true,
        switched: false,
        scope: false,
    };
    let mut page = vec![led(wave)];
    if magnification != "none" {
        page.push(Block {
            title: None,
            help: None,
            params: EDGE_SETTINGS.to_vec(),
            dependents: false,
            switched: true,
            scope: false,
        });
    }
    page.push(led(dragging));
    page
}

/// The groups of the page of `effect` for the values written in `assignment`.
pub fn blocks_of(effect: &EffectInfo, assignment: &Assignment) -> Vec<Block> {
    let chosen = |name: &str| {
        effect
            .param(name)
            .and_then(|spec| assignment.value_of(None, spec).as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    blocks(&chosen("magnification"), &chosen("drag"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_has_two_groups_each_led_by_its_choice() {
        let page = blocks("wave", "organic");
        assert_eq!(page.len(), 3);
        assert_eq!(
            page[0].params,
            ["magnification", "magnification_scale", "influence"]
        );
        // The background that follows the icons: a switch, its settings under it while it is on.
        assert_eq!(page[1].params, EDGE_SETTINGS);
        assert!(page[1].switched && !page[1].dependents);
        assert_eq!(page[2].params[0], "drag");
        assert_eq!(page[2].params[1..], DRAG_SETTINGS);
        assert!(page[0].dependents && page[2].dependents);
        assert!(page.iter().all(|block| block.title.is_none()));
    }

    #[test]
    fn the_settings_of_a_group_show_only_while_its_choice_is_not_none() {
        // No wave: neither its settings nor the background that follows it.
        let still = blocks("none", "organic");
        assert_eq!(still.len(), 2);
        assert_eq!(still[0].params, ["magnification"]);
        assert_eq!(still[1].params.len(), 12);
        assert_eq!(blocks("wave", "none")[2].params, ["drag"]);
        assert_eq!(blocks("wave", "none")[0].params.len(), 3);
        let neither = blocks("none", "none");
        assert_eq!(neither[0].params, ["magnification"]);
        assert_eq!(neither[1].params, ["drag"]);
        // A word from the future keeps every setting of its group.
        assert_eq!(blocks("ripple", "springy")[0].params.len(), 3);
        assert_eq!(blocks("ripple", "springy")[2].params.len(), 12);
    }

    #[test]
    fn every_parameter_of_the_effect_is_known_to_the_page_once() {
        let mut seen: Vec<&str> = blocks("wave", "organic")
            .into_iter()
            .flat_map(|block| block.params)
            .collect();
        seen.sort_unstable();
        let mut known = KNOWN.to_vec();
        known.sort_unstable();
        assert_eq!(seen, known);
        assert_eq!(
            KNOWN.len(),
            2 + MAGNIFICATION_SETTINGS.len() + EDGE_SETTINGS.len() + DRAG_SETTINGS.len()
        );
    }
}
