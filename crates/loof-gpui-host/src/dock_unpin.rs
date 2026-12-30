//! What an item leaving the Dock or a group leaves behind: the icon unpinned
//! vanishes where it is drawn, a group ungrouped comes apart there. Without the Effect
//! gloof-dock-app-response, or with its Unpin or its Ungroup set to none, both only fade; with it,
//! each plays the preset the Effect chooses (`unpin`: fade, poof, burn, zap, pop, swirl, shatter;
//! `ungroup`: dislock, burst, fade, zap), in the common colour, for a share of the common duration,
//! with its number of particles and its spread (times the intensity). Drawn over the Dock, in window
//! coordinates, frame by frame.
//!
//! The animation follows the action, not the gesture: a drag off the Dock, a context menu
//! or the Flyout of a group all end in the same [`DockAction`], which the Dock performs in one place
//! (`Dock::perform`). The origin only supplies where the icon is drawn when the action starts
//! ([`Spot`]).

use std::sync::Arc;
use std::time::Instant;

use gpui::{AnyElement, IntoElement, ParentElement, Pixels, Point, Styled, div, img, point, px};
use loof_style::motion::{self, Piece, Subject, Tint, Vanishing};
// The curves and the poses are `loof_style::motion`'s, shared with the previews of Settings.
#[cfg(test)]
use loof_style::motion::{ease_in_cubic as ease_in, ease_out, group_cell as cell, jitter, span};
use loof_style::{Rgba, UngroupAnimation, UnpinAnimation};
use serde_json::Value;

use crate::args::Edge;
use crate::dock::Transformed;
use crate::dock_group::DropPlace;
use crate::dock_theme::{self, Unpin};

/// An action that makes an item leave the Dock or a group, or arrive in it, or that launches it,
/// whatever started it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DockAction {
    /// Launches item `key`: an application (a new instance when it runs), or opens a pinned file or
    /// folder. Its icon answers until the application's window appears (`dock_launch`).
    Launch { key: String },
    /// Runs the jump-list task `action_id` of application `key`, which opened the menu it comes
    /// from: it launches like [`Self::Launch`], so the icon of `key` answers it too. The
    /// task itself is the core's (an opaque, one-shot action); the key only tells the Dock whose
    /// icon animates.
    JumpTask { key: String, action_id: String },
    /// Pins each of `paths`, in order: at the end of the pinned items, or into group `onto`.
    /// The core names the new items; its snapshot shows them.
    PinPath {
        paths: Vec<std::path::PathBuf>,
        onto: Option<String>,
    },
    /// Unpins item `key`: an application, a file, a folder, or a whole group with its items.
    Unpin { key: String },
    /// Dissolves group `key`: its `items`, still pinned, take its place.
    Ungroup { key: String, items: Vec<String> },
    /// Moves application `key` out of its group, next to the neighbour `place` names on the Dock,
    /// or right after the group without one.
    MoveOut {
        key: String,
        place: Option<DropPlace>,
    },
}

impl DockAction {
    /// The action a command performs, if it is one: an `app.launch`, a jump-list task that names
    /// its application, a `dock.pin` that unpins, a `dock.ungroup` of an application. How a menu, which only knows commands, reaches the Dock's
    /// entry point.
    pub fn of_command(method: &str, params: &Value) -> Option<Self> {
        use loof_ipc::dock::method;
        let key = params.get("app_key")?.as_str()?.to_owned();
        let named = |field: &str| params.get(field).and_then(Value::as_str).map(str::to_owned);
        match method {
            method::LAUNCH => Some(Self::Launch { key }),
            method::JUMPLIST_EXEC => Some(Self::JumpTask {
                key,
                action_id: named("action_id")?,
            }),
            method::PIN if params.get("pinned").and_then(Value::as_bool) == Some(false) => {
                Some(Self::Unpin { key })
            }
            method::UNGROUP => {
                let place = named("before")
                    .map(DropPlace::Before)
                    .or_else(|| named("after").map(DropPlace::After));
                Some(Self::MoveOut { key, place })
            }
            _ => None,
        }
    }

    /// The commands that perform it. A group is dissolved item by item, last first: each lands
    /// right after the group, so they keep its order, and the core dissolves the group once a
    /// single item is left in it.
    pub fn commands(&self) -> Vec<(&'static str, Value)> {
        use loof_ipc::dock::method;
        match self {
            Self::Launch { key } => vec![(method::LAUNCH, serde_json::json!({ "app_key": key }))],
            Self::JumpTask { key, action_id } => vec![(
                method::JUMPLIST_EXEC,
                serde_json::json!({ "action_id": action_id, "app_key": key }),
            )],
            Self::PinPath { paths, onto } => crate::dock_drop::commands(paths, onto.as_deref())
                .into_iter()
                .map(|params| (crate::dock_drop::PIN_PATH, params))
                .collect(),
            Self::Unpin { key } => vec![(
                method::PIN,
                serde_json::json!({ "app_key": key, "pinned": false }),
            )],
            Self::Ungroup { items, .. } => items
                .iter()
                .skip(1)
                .rev()
                .map(|item| (method::UNGROUP, serde_json::json!({ "app_key": item })))
                .collect(),
            Self::MoveOut { key, place } => {
                vec![crate::dock_group::ungroup_command(key, place.as_ref())]
            }
        }
    }

    /// The item it applies to: none yet for a path, which the core has not named.
    pub fn key(&self) -> &str {
        match self {
            Self::PinPath { .. } => "",
            Self::Launch { key }
            | Self::JumpTask { key, .. }
            | Self::Unpin { key }
            | Self::Ungroup { key, .. }
            | Self::MoveOut { key, .. } => key,
        }
    }
}

/// Where the icon an action applies to is drawn when the action starts: the only thing its origin
/// supplies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    /// At rest in the Dock (its context menu): the item, or the tile of the group it is in.
    Rest,
    /// At `center` of the Dock's window, `size` px wide: lifted under the pointer by a drag.
    Window { center: Point<Pixels>, size: f32 },
    /// At `center` of the screen, `size` px wide: an icon of a group Flyout, in its own window.
    Screen { center: Point<Pixels>, size: f32 },
}

/// Centre of an icon `along` the Dock at `edge`, whose capsule is centred on `middle`, moved `dy`
/// toward the screen edge (a lifted icon has a negative `dy`): window coordinates.
pub fn icon_center(edge: Edge, middle: Point<Pixels>, along: f32, dy: f32) -> Point<Pixels> {
    match edge {
        Edge::Bottom => point(px(along), middle.y + px(dy)),
        Edge::Top => point(px(along), middle.y - px(dy)),
        Edge::Left => point(middle.x - px(dy), px(along)),
        Edge::Right => point(middle.x + px(dy), px(along)),
    }
}

/// The screen point `at` in the Dock window `frame`. The Dock draws only in its window: a point
/// beyond it (a Flyout icon past its headroom) is brought back to its edge, so the animation shows.
pub fn in_window(at: Point<Pixels>, frame: gpui::Bounds<Pixels>) -> Point<Pixels> {
    let local = at - frame.origin;
    let keep =
        |value: Pixels, extent: Pixels| f32::from(value).clamp(0., f32::from(extent).max(0.));
    point(
        px(keep(local.x, frame.size.width)),
        px(keep(local.y, frame.size.height)),
    )
}

/// The sober fade of an icon unpinned without the Effect, in milliseconds.
pub const FADE_MS: f32 = 180.;

/// Colour of the particles without the Effect (`--primary-300` of Gloof, the colour of movement;
/// the 200 is the call for attention's). A fade draws none: kept for the day a preset does.
const PARTICLES: Rgba = Rgba {
    r: 0xc8 as f32 / 255.,
    g: 0x87 as f32 / 255.,
    b: 0xd3 as f32 / 255.,
    a: 1.,
};

/// What vanishes.
#[derive(Clone)]
pub enum Leaving {
    /// The icon of an item unpinned (none drawn yet: only the particles).
    Icon(Option<Arc<gpui::Image>>),
    /// The icons of a group ungrouped, as its tile shows them (four at most).
    Group(Vec<Option<Arc<gpui::Image>>>),
}

/// An icon (or a group) leaving the Dock, vanishing where it was drawn when the action started.
#[derive(Clone)]
pub struct Vanish {
    pub center: gpui::Point<gpui::Pixels>,
    /// Size of the icon as it was drawn when the action started.
    pub size: f32,
    pub leaving: Leaving,
    pub started: Instant,
    /// The Unpin and Ungroup situations of the Effect gloof-dock-app-response, `None` when it is off.
    pub effect: Option<Unpin>,
}

impl Vanish {
    /// How long it lasts: the Effect's, or the sober fade without it or with the situation at none.
    pub fn duration_ms(&self) -> f32 {
        let animated = self.effect.filter(|effect| match self.leaving {
            Leaving::Icon(_) => effect.unpin != UnpinAnimation::None,
            Leaving::Group(_) => effect.ungroup != UngroupAnimation::None,
        });
        animated.map_or(FADE_MS, |effect| effect.duration_ms)
    }

    /// From 0 at the release to 1 when it is over.
    pub fn progress(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.started).as_secs_f32() * 1_000.;
        (elapsed / self.duration_ms().max(1.)).clamp(0., 1.)
    }

    pub fn running(&self, now: Instant) -> bool {
        self.progress(now) < 1.
    }

    /// The animation it plays: the Effect's preset, or a fade (without the Effect, and for none).
    pub fn unpin(&self) -> UnpinAnimation {
        match self.effect.map(|effect| effect.unpin) {
            Some(UnpinAnimation::None) | None => UnpinAnimation::Fade,
            Some(unpin) => unpin,
        }
    }

    pub fn ungroup(&self) -> UngroupAnimation {
        match self.effect.map(|effect| effect.ungroup) {
            Some(UngroupAnimation::None) | None => UngroupAnimation::Fade,
            Some(ungroup) => ungroup,
        }
    }

    fn color(&self) -> Rgba {
        self.effect.map_or(PARTICLES, |effect| effect.color)
    }

    fn particles(&self) -> u32 {
        self.effect.map_or(7, |effect| effect.particles).max(1)
    }

    fn spread(&self) -> f32 {
        self.effect.map_or(30., |effect| effect.spread)
    }

    /// Where the icon is and how the Effect spreads its particles: what the poses are drawn from.
    fn vanishing(&self) -> Vanishing {
        Vanishing {
            center: (f32::from(self.center.x), f32::from(self.center.y)),
            size: self.size,
            particles: self.particles(),
            spread: self.spread(),
        }
    }
}

fn with_alpha(color: Rgba, alpha: f32) -> gpui::Rgba {
    dock_theme::color(Rgba {
        a: color.a * alpha.clamp(0., 1.),
        ..color
    })
}

/// A disc of `radius` centred on (`x`, `y`).
fn dot(radius: f32, color: Rgba, alpha: f32, x: f32, y: f32) -> AnyElement {
    div()
        .absolute()
        .left(px(x - radius))
        .top(px(y - radius))
        .size(px(2. * radius))
        .rounded_full()
        .bg(with_alpha(color, alpha))
        .into_any_element()
}

/// A bar `length` long and `thick` wide, centred on (`x`, `y`) and turned `angle` radians.
fn bar(length: f32, thick: f32, angle: f32, color: Rgba, alpha: f32, x: f32, y: f32) -> AnyElement {
    div()
        .absolute()
        .left(px(x - length / 2.))
        .top(px(y - thick / 2.))
        .w(px(length))
        .h(px(thick))
        .child(Transformed::new(
            div()
                .w(px(length))
                .h(px(thick))
                .rounded_full()
                .bg(with_alpha(color, alpha)),
            1.,
            angle.to_degrees(),
        ))
        .into_any_element()
}

/// An image `side` px wide centred on (`x`, `y`), scaled, turned `tilt` degrees and faded.
pub(crate) fn picture(
    image: &Option<Arc<gpui::Image>>,
    side: f32,
    x: f32,
    y: f32,
    scale: f32,
    tilt: f32,
    opacity: f32,
) -> Option<AnyElement> {
    let image = image.clone()?;
    if opacity <= 0.01 || scale <= 0.01 {
        return None;
    }
    Some(
        div()
            .absolute()
            .left(px(x - side / 2.))
            .top(px(y - side / 2.))
            .size(px(side))
            .opacity(opacity.clamp(0., 1.))
            .child(Transformed::new(img(image).size(px(side)), scale, tilt))
            .into_any_element(),
    )
}

/// The vanishing icon or group at `progress`, over the whole window.
pub fn element(vanish: &Vanish, progress: f32) -> gpui::Div {
    let layer = div().absolute().top_0().left_0().size_full();
    let children = match &vanish.leaving {
        Leaving::Icon(image) => unpin(vanish, image, progress),
        Leaving::Group(images) => ungroup(vanish, images, progress),
    };
    layer.children(children)
}

/// The colour a piece is drawn in.
fn tinted(vanish: &Vanish, tint: Tint) -> Rgba {
    match tint {
        Tint::Effect => vanish.color(),
        Tint::White => Rgba::new(1., 1., 1., 1.),
        Tint::Flame(index) => motion::FLAMES[index % motion::FLAMES.len()],
    }
}

/// The element of one piece of a pose: `image` is the icon that leaves, `cells` the images of the
/// cells of a group that is ungrouped. A piece of an image that is not there is not drawn.
fn draw(
    vanish: &Vanish,
    piece: &Piece,
    image: &Option<Arc<gpui::Image>>,
    cells: &[Option<Arc<gpui::Image>>],
) -> Option<AnyElement> {
    match *piece {
        Piece::Dot {
            x,
            y,
            radius,
            tint,
            alpha,
        } => Some(dot(radius, tinted(vanish, tint), alpha, x, y)),
        Piece::Bar {
            x,
            y,
            length,
            thick,
            angle,
            tint,
            alpha,
        } => Some(bar(length, thick, angle, tinted(vanish, tint), alpha, x, y)),
        Piece::Ring {
            x,
            y,
            radius,
            border,
            tint,
            alpha,
        } => Some(
            div()
                .absolute()
                .left(px(x - radius))
                .top(px(y - radius))
                .size(px(2. * radius))
                .rounded_full()
                .border(px(border))
                .border_color(with_alpha(tinted(vanish, tint), alpha))
                .into_any_element(),
        ),
        Piece::Frame {
            x,
            y,
            side,
            radius,
            border,
            tint,
            alpha,
            fill,
        } => {
            let color = tinted(vanish, tint);
            Some(
                div()
                    .absolute()
                    .left(px(x - side / 2.))
                    .top(px(y - side / 2.))
                    .size(px(side))
                    .rounded(px(radius))
                    .border(px(border))
                    .border_color(with_alpha(color, alpha))
                    .bg(with_alpha(color, fill))
                    .into_any_element(),
            )
        }
        Piece::Picture {
            subject,
            side,
            x,
            y,
            scale,
            tilt,
            opacity,
        } => {
            let source = match subject {
                Subject::Icon => image,
                Subject::Cell(index) => cells.get(index).unwrap_or(&None),
            };
            picture(source, side, x, y, scale, tilt, opacity)
        }
        Piece::Remains {
            x,
            y,
            width,
            height,
            side,
        } => {
            let image = image.clone()?;
            Some(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(width))
                    .h(px(height))
                    .overflow_hidden()
                    .child(
                        img(image)
                            .absolute()
                            .left_0()
                            .top(px(height - side))
                            .size(px(side)),
                    )
                    .into_any_element(),
            )
        }
        Piece::Shard {
            quarter: (qx, qy),
            x,
            y,
            half,
            side,
            tilt,
            opacity,
        } => {
            let image = image.clone()?;
            Some(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .size(px(half))
                    .opacity(opacity.clamp(0., 1.))
                    .child(Transformed::new(
                        div().size(px(half)).overflow_hidden().child(
                            img(image)
                                .absolute()
                                .left(px(-qx * half))
                                .top(px(-qy * half))
                                .size(px(side)),
                        ),
                        1.,
                        tilt,
                    ))
                    .into_any_element(),
            )
        }
    }
}

fn unpin(vanish: &Vanish, image: &Option<Arc<gpui::Image>>, p: f32) -> Vec<AnyElement> {
    motion::unpin_pieces(vanish.unpin(), p, &vanish.vanishing())
        .iter()
        .filter_map(|piece| draw(vanish, piece, image, &[]))
        .collect()
}

fn ungroup(vanish: &Vanish, images: &[Option<Arc<gpui::Image>>], p: f32) -> Vec<AnyElement> {
    motion::ungroup_pieces(vanish.ungroup(), p, images.len(), &vanish.vanishing())
        .iter()
        .filter_map(|piece| draw(vanish, piece, &None, images))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vanish(leaving: Leaving, effect: Option<Unpin>) -> Vanish {
        Vanish {
            center: gpui::point(px(100.), px(80.)),
            size: 48.,
            leaving,
            started: Instant::now(),
            effect,
        }
    }

    fn effect(unpin: UnpinAnimation, ungroup: UngroupAnimation) -> Unpin {
        Unpin {
            unpin,
            ungroup,
            color: Rgba::new(1., 1., 1., 1.),
            duration_ms: 520.,
            particles: 7,
            spread: 30.,
        }
    }

    #[test]
    fn without_the_effect_it_is_a_short_fade() {
        let plain = vanish(Leaving::Icon(None), None);
        assert_eq!(plain.unpin(), UnpinAnimation::Fade);
        assert_eq!(plain.ungroup(), UngroupAnimation::Fade);
        assert_eq!(plain.duration_ms(), FADE_MS);
        let start = plain.started;
        let after = |ms: u64| start + std::time::Duration::from_millis(ms);
        assert!(plain.running(after(100)));
        assert!(!plain.running(after(FADE_MS as u64)));
    }

    /// An Unpin or an Ungroup set to none fades for as long as without the Effect, whatever the
    /// duration; the other of the two goes on to play its own animation.
    #[test]
    fn a_situation_set_to_none_only_fades_and_the_other_plays_on() {
        let tuned = |unpin, ungroup| Unpin {
            duration_ms: 800.,
            ..effect(unpin, ungroup)
        };
        let icon = vanish(
            Leaving::Icon(None),
            Some(tuned(UnpinAnimation::None, UngroupAnimation::Zap)),
        );
        assert_eq!(icon.unpin(), UnpinAnimation::Fade);
        assert_eq!(icon.duration_ms(), FADE_MS);
        let group = vanish(
            Leaving::Group(vec![None, None]),
            Some(tuned(UnpinAnimation::None, UngroupAnimation::Zap)),
        );
        assert_eq!(group.ungroup(), UngroupAnimation::Zap);
        assert_eq!(group.duration_ms(), 800.);
        let icon = vanish(
            Leaving::Icon(None),
            Some(tuned(UnpinAnimation::Poof, UngroupAnimation::None)),
        );
        assert_eq!(
            (icon.unpin(), icon.duration_ms()),
            (UnpinAnimation::Poof, 800.)
        );
        let group = vanish(
            Leaving::Group(vec![None, None]),
            Some(tuned(UnpinAnimation::Poof, UngroupAnimation::None)),
        );
        assert_eq!(group.ungroup(), UngroupAnimation::Fade);
        assert_eq!(group.duration_ms(), FADE_MS);
    }

    #[test]
    fn every_preset_draws_at_every_stage_and_ends_with_nothing_left() {
        let unpins = [
            UnpinAnimation::Fade,
            UnpinAnimation::Poof,
            UnpinAnimation::Burn,
            UnpinAnimation::Zap,
            UnpinAnimation::Pop,
            UnpinAnimation::Swirl,
            UnpinAnimation::Shatter,
        ];
        let ungroups = [
            UngroupAnimation::Dislock,
            UngroupAnimation::Burst,
            UngroupAnimation::Fade,
            UngroupAnimation::Zap,
        ];
        for unpin_preset in unpins {
            let icon = vanish(
                Leaving::Icon(None),
                Some(effect(unpin_preset, UngroupAnimation::Dislock)),
            );
            for step in 0..=10 {
                // Particles are drawn without an image: the presets that have some show them.
                let drawn = unpin(&icon, &None, step as f32 / 10.);
                if step == 5 && unpin_preset != UnpinAnimation::Fade {
                    assert!(!drawn.is_empty(), "{unpin_preset:?} mid-way");
                }
            }
        }
        for ungroup_preset in ungroups {
            let group = vanish(
                Leaving::Group(vec![None, None, None]),
                Some(effect(UnpinAnimation::Poof, ungroup_preset)),
            );
            for step in 0..=10 {
                let _ = ungroup(&group, &[None, None, None], step as f32 / 10.);
            }
        }
    }

    #[test]
    fn the_cells_of_a_tile_sit_in_a_two_by_two_grid() {
        assert_eq!(cell(0, 4, 50.), (-12., -12.));
        assert_eq!(cell(3, 4, 50.), (12., 12.));
        // Two icons: side by side on the middle row; three: the last one centred.
        assert_eq!(cell(1, 2, 50.), (12., 0.));
        assert_eq!(cell(2, 3, 50.), (0., 12.));
    }

    #[test]
    fn a_command_that_launches_unpins_or_moves_out_is_a_dock_action() {
        use loof_ipc::dock::method;
        let unpin = DockAction::Unpin { key: "a".into() };
        let launch = DockAction::Launch { key: "a".into() };
        let out = |place| DockAction::MoveOut {
            key: "a".into(),
            place,
        };
        // What the menus send is read back as the action that sends it.
        for action in [
            launch.clone(),
            unpin.clone(),
            out(None),
            out(Some(DropPlace::Before("b".into()))),
            out(Some(DropPlace::After("b".into()))),
        ] {
            let [(method, params)] = action.commands().try_into().expect("one command");
            assert_eq!(DockAction::of_command(method, &params), Some(action));
        }
        // A jump-list task that names its application is one: it launches like a click.
        let task = DockAction::JumpTask {
            key: "a".into(),
            action_id: "x".into(),
        };
        let [(method, params)] = task.commands().try_into().expect("one command");
        assert_eq!(method, method::JUMPLIST_EXEC);
        assert_eq!(
            params,
            serde_json::json!({ "action_id": "x", "app_key": "a" })
        );
        assert_eq!(DockAction::of_command(method, &params), Some(task.clone()));
        assert_eq!(task.key(), "a");
        // Pinning, or any other command, is not one.
        let pin = serde_json::json!({ "app_key": "a", "pinned": true });
        assert_eq!(DockAction::of_command(method::PIN, &pin), None);
        let jumplist = serde_json::json!({ "action_id": "x" });
        assert_eq!(
            DockAction::of_command(method::JUMPLIST_EXEC, &jumplist),
            None
        );
        assert_eq!(
            DockAction::of_command(method::PIN, &serde_json::json!({ "pinned": false })),
            None
        );
        assert_eq!(unpin.key(), "a");
        assert_eq!(launch.key(), "a");
    }

    #[test]
    fn a_group_is_dissolved_from_its_last_item_and_keeps_its_first() {
        let ungroup = DockAction::Ungroup {
            key: "group:1".into(),
            items: vec!["x".into(), "y".into(), "z".into()],
        };
        let keys: Vec<Value> = ungroup
            .commands()
            .into_iter()
            .map(|(method, params)| {
                assert_eq!(method, loof_ipc::dock::method::UNGROUP);
                params["app_key"].clone()
            })
            .collect();
        assert_eq!(keys, ["z", "y"]);
        assert_eq!(ungroup.key(), "group:1");
    }

    #[test]
    fn the_icon_centre_moves_toward_the_screen_edge_by_dy() {
        let middle = point(px(400.), px(130.));
        let at = |x: f32, y: f32| point(px(x), px(y));
        assert_eq!(icon_center(Edge::Bottom, middle, 90., 0.), at(90., 130.));
        assert_eq!(icon_center(Edge::Bottom, middle, 90., -40.), at(90., 90.));
        assert_eq!(icon_center(Edge::Top, middle, 90., -40.), at(90., 170.));
        assert_eq!(icon_center(Edge::Left, middle, 90., -40.), at(440., 90.));
        assert_eq!(icon_center(Edge::Right, middle, 90., -40.), at(360., 90.));
    }

    #[test]
    fn a_screen_point_is_brought_into_the_dock_window() {
        let frame = gpui::Bounds::new(point(px(100.), px(800.)), gpui::size(px(1000.), px(280.)));
        let at = |x: f32, y: f32| point(px(x), px(y));
        assert_eq!(in_window(at(400., 900.), frame), at(300., 100.));
        // Past the headroom of the window, or beside it: on its edge.
        assert_eq!(in_window(at(400., 600.), frame), at(300., 0.));
        assert_eq!(in_window(at(1500., 1200.), frame), at(1000., 280.));
    }

    #[test]
    fn eases_start_at_zero_and_end_at_one() {
        assert_eq!(ease_out(0.), 0.);
        assert_eq!(ease_out(1.), 1.);
        assert!(ease_out(0.5) > 0.5 && ease_in(0.5) < 0.5);
        assert_eq!(span(0.5, 0.25, 0.75), 0.5);
        for index in 0..50 {
            assert!((-1. ..=1.).contains(&jitter(index, 3)));
        }
    }
}
