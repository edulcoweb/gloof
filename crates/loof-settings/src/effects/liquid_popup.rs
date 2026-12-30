//! The popup miniature of the cards of the Liquid Effect: a small rounded surface that opens
//! with the normal animation of Popup motion (a fade and a slight zoom), whose outline ripples as a
//! liquid does, then calms.
//!
//! Nothing here is invented: the outline is [`loof_style::popup_body::PopupBody`], the body the host
//! gives a popup (the same preset, physics and amount as the card's Docks), fed with the pose of the
//! entrance and the exit of Popup motion ([`loof_style::popup_motion::Motion::DEFAULT`]). Liquid
//! does not move the popup, it only makes its material liquid: the popup does not bounce, its edges
//! feel the inertia of the zoom and ring.
//!
//! The body runs on a virtual popup of [`REAL`] px, a small Flyout, once, frame by frame at 60 Hz,
//! when the cards are built; a card then only reads the frame its playhead stands at, and draws the
//! outline as a path along the ring. The card is [`SHRINK`] times smaller than that popup, and the
//! real swing of the outline (a few px) would not show at that size: it is drawn at its real size
//! in px, that is [`SHRINK`] times larger than the card's scale says ([`GAIN`]).

use std::rc::Rc;

use gpui::{AnyElement, Hsla, PathBuilder, canvas, div, point, prelude::*, px};
use loof_gpui_kit::playback::Playhead;
use loof_gpui_kit::tokens::{Tokens, alpha_hsla};
use loof_style::popup_body::{PopupBody, PopupLiquid};
use loof_style::popup_motion::{
    Motion, Pose, enter_pose, entry_origin, entry_progress, entry_shift, exit_pose,
};
use loof_style::{PopupEasing, PopupOrigin};

use super::popup_card::{
    CENTER, ENTER_LEAD_MS, EXIT_GONE_MS, H, MAX_TRAVEL, POPUP, RETURN_MS, Stage, TRAVEL_SCALE,
    TRIGGER_LOCAL, W, card_contents, miniature, outline, placed, popup_scene, trigger,
};

/// The virtual popup the body runs on, in px: a small Flyout, with the corner radius of one.
const REAL: (f32, f32) = (300., 240.);
const RADIUS: f32 = 8.;
/// What the window of that popup leaves around it, on each side, px.
const ROOM: [f32; 4] = [6.; 4];
/// How many times smaller the card is than the virtual popup.
const SHRINK: f32 = REAL.0 / POPUP.0;
/// The swing of the outline is drawn this many times larger than the card's scale says: at its real
/// size in px.
pub const GAIN: f32 = SHRINK;
/// The step of the simulation, as a 60 Hz screen draws it.
const STEP_MS: f32 = 1_000. / 60.;
/// The popup stays open this long after its entrance, ms: the liquid rings and calms (about a
/// second), then the popup leaves.
const SETTLE_MS: f32 = 1_300.;

/// The motion of the card: the Spring preset of Popup motion from the trigger (as the host's
/// tests of the body play it), and its default exit, a fade.
fn motion() -> Motion {
    Motion {
        enter_scale: 0.92,
        distance: 32.,
        enter_bounce: 3.5,
        origin: PopupOrigin::Auto,
        enter_ms: 360.,
        enter_easing: PopupEasing::Emphasized,
        ..Motion::DEFAULT
    }
}

/// What the card of one liquid plays: the outline of the body, a frame at a time, from the moment the
/// popup opens to the moment it leaves.
#[derive(Clone)]
pub struct PopupScene {
    shared: Option<Rc<Shared>>,
}

struct Shared {
    motion: Motion,
    /// Where the card's popup zooms from, and the slide it starts from, in px of the card.
    origin: (f32, f32),
    shift: (f32, f32),
    /// The resting ring: x, y and the outward normal of each node.
    ring: Vec<[f32; 4]>,
    /// The outward displacement of each node, px, a frame at a time: the opening and the time it
    /// stays open, then the exit.
    enter: Vec<Vec<f32>>,
    exit: Vec<Vec<f32>>,
}

impl PopupScene {
    /// The scene of `liquid`. Nothing moves, and the card stays as it is, for an amount of 0.
    pub fn run(liquid: &PopupLiquid) -> Self {
        let motion = motion();
        let Some(mut body) = PopupBody::new(liquid, REAL, [RADIUS; 4], ROOM) else {
            return Self { shared: None };
        };
        // The virtual popup grows from its trigger, which sits where the card's does.
        let trigger = (TRIGGER_LOCAL.0 * SHRINK, TRIGGER_LOCAL.1 * SHRINK);
        let pivot = entry_origin(motion.origin, false, REAL, Some(trigger), None);
        let shift = entry_shift(pivot, REAL, motion.distance);
        let origin = entry_origin(motion.origin, false, POPUP, Some(TRIGGER_LOCAL), None);
        let travel = (motion.distance * TRAVEL_SCALE).min(MAX_TRAVEL);
        let enter_at = |ms: f32| enter_pose(&motion, entry_progress(ms, motion.enter_ms), shift);
        let exit_at = |ms: f32| exit_pose(&motion, entry_progress(ms, motion.exit_ms), shift);
        let ring: Vec<[f32; 4]> = body
            .body()
            .nodes()
            .iter()
            .map(|node| [node.x, node.y, node.nx, node.ny])
            .collect();
        let read = |body: &PopupBody| -> Vec<f32> {
            (0..ring.len()).map(|i| body.body().deviation(i)).collect()
        };

        body.enter(pivot, enter_at(0.));
        let steps = ((motion.enter_ms + SETTLE_MS) / STEP_MS).ceil() as usize + 1;
        let mut enter = Vec::with_capacity(steps);
        for step in 0..steps {
            let ms = step as f32 * STEP_MS;
            body.advance(ms / 1_000., |s| enter_at(s * 1_000.));
            enter.push(read(&body));
        }
        body.leave(pivot);
        let steps = (motion.exit_ms / STEP_MS).ceil() as usize + 1;
        let mut exit = Vec::with_capacity(steps);
        for step in 0..steps {
            let ms = step as f32 * STEP_MS;
            body.advance(ms / 1_000., |s| exit_at(s * 1_000.));
            exit.push(read(&body));
        }
        Self {
            shared: Some(Rc::new(Shared {
                motion,
                origin,
                shift: entry_shift(origin, POPUP, travel),
                ring,
                enter,
                exit,
            })),
        }
    }

    /// The scene of the card of `character` at `amount`, on its preset.
    #[cfg(test)]
    pub fn of(character: loof_style::DockLiquid, amount: f32) -> Self {
        Self::run(&PopupLiquid::preset(character, amount))
    }

    /// The length of the demonstration, in milliseconds; zero when nothing moves (an amount of 0).
    pub fn demo_ms(&self) -> f32 {
        match &self.shared {
            Some(shared) => {
                ENTER_LEAD_MS
                    + shared.motion.enter_ms
                    + SETTLE_MS
                    + shared.motion.exit_ms
                    + EXIT_GONE_MS
                    + RETURN_MS
            }
            None => 0.,
        }
    }

    /// The pose and the outline of the popup `ms` into the demonstration, or `None` while it is not
    /// there. The outline is the displacement of each node of the ring, px (`None`: at rest).
    fn at(&self, ms: f32) -> Option<(Pose, Option<&[f32]>)> {
        let shared = self.shared.as_ref()?;
        let motion = &shared.motion;
        let opens = ENTER_LEAD_MS;
        let leaves = opens + motion.enter_ms + SETTLE_MS;
        let ends = leaves + motion.exit_ms;
        let returns = ends + EXIT_GONE_MS;
        if ms < opens {
            None
        } else if ms < leaves {
            let since = ms - opens;
            let pose = enter_pose(motion, entry_progress(since, motion.enter_ms), shared.shift);
            Some((pose, pick(&shared.enter, since)))
        } else if ms < ends {
            let since = ms - leaves;
            let pose = exit_pose(motion, entry_progress(since, motion.exit_ms), shared.shift);
            Some((pose, pick(&shared.exit, since)))
        } else if ms < returns {
            None
        } else {
            // Back in place, fading in, still.
            let back = entry_progress(ms - returns, RETURN_MS);
            Some((
                Pose {
                    opacity: back,
                    ..Pose::REST
                },
                None,
            ))
        }
    }

    #[cfg(test)]
    /// The farthest the outline stands from the resting surface in the whole demonstration, px, and
    /// the time it takes to come within `within` px of it for good, ms after the entrance.
    pub fn swing(&self, within: f32) -> (f32, f32) {
        let Some(shared) = &self.shared else {
            return (0., 0.);
        };
        let peak = |frame: &Vec<f32>| frame.iter().fold(0f32, |most, d| most.max(d.abs()));
        let peaks: Vec<f32> = shared.enter.iter().map(peak).collect();
        let most = peaks.iter().copied().fold(0., f32::max);
        let calm = peaks
            .iter()
            .rposition(|p| *p > within)
            .map_or(0., |at| (at + 1) as f32 * STEP_MS);
        (most, calm)
    }

    /// The stage of the popup in the card: the pose as the card draws it, and the point it zooms
    /// about.
    fn stage(&self, pose: Pose) -> Stage {
        Stage {
            pose: miniature(pose),
            origin: self.shared.as_ref().map_or(CENTER, |shared| shared.origin),
        }
    }

    /// The outline of the surface at `stage`, in the coordinates of the card's scene, with the
    /// outline `deviation` (the rest when `None`).
    fn points(&self, stage: Stage, deviation: Option<&[f32]>) -> Vec<(f32, f32)> {
        let Some(shared) = &self.shared else {
            return Vec::new();
        };
        let (left, top, s) = placed(stage);
        shared
            .ring
            .iter()
            .enumerate()
            .map(|(i, [x, y, nx, ny])| {
                let d = deviation.and_then(|d| d.get(i)).copied().unwrap_or(0.) * GAIN;
                let (x, y) = (x + nx * d, y + ny * d);
                (left + x / SHRINK * s, top + y / SHRINK * s)
            })
            .collect()
    }

    /// The card's scene with the popup at `stage`: the trigger, the surface, and what it holds.
    fn scene(
        &self,
        stage: Option<(Stage, Option<&[f32]>)>,
        ghost: Option<Stage>,
        pressed: bool,
        t: &Tokens,
    ) -> AnyElement {
        let mut scene = div().size_full().relative().child(trigger(pressed, t));
        if let Some((stage, deviation)) = stage {
            let points = self.points(stage, deviation);
            let (left, top, s) = placed(stage);
            let opacity = stage.pose.opacity;
            let c = &t.colors;
            scene = scene.child(surface(
                points,
                alpha_hsla(c.surface, opacity),
                alpha_hsla(c.primary_300, 0.6 * opacity),
            ));
            scene = scene.child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(POPUP.0 * s))
                    .h(px(POPUP.1 * s))
                    .opacity(opacity)
                    .children(card_contents(s, t))
                    .child(wake_glyph(s, t)),
            );
        }
        scene
            .children(ghost.map(|ghost| outline(ghost, t)))
            .into_any_element()
    }

    /// The card at `head`: playing, or the popup open with the start of its entrance outlined.
    pub fn draw(&self, head: Playhead, t: &Tokens) -> AnyElement {
        match head {
            Playhead::Playing(elapsed) => {
                let ms = elapsed.as_secs_f32() * 1_000.;
                let pressed = self.shared.as_ref().is_some_and(|shared| {
                    ms >= ENTER_LEAD_MS && ms < ENTER_LEAD_MS + shared.motion.enter_ms
                });
                let stage = self
                    .at(ms)
                    .map(|(pose, deviation)| (self.stage(pose), deviation));
                self.scene(stage, None, pressed, t)
            }
            Playhead::Rest => match &self.shared {
                Some(shared) => {
                    let start = enter_pose(&shared.motion, 0., shared.shift);
                    let ghost = self.stage(Pose {
                        opacity: 1.,
                        ..start
                    });
                    let ghost =
                        (ghost.pose.scale != 1. || ghost.pose.offset != (0., 0.)).then_some(ghost);
                    self.scene(Some((Stage::REST, None)), ghost, false, t)
                }
                None => popup_scene(Some(Stage::REST), None, false, t),
            },
            // Reduced motion leaves the popups still: nothing to outline.
            Playhead::Reduced => self.scene(Some((Stage::REST, None)), None, false, t),
        }
    }
}

/// The frame of `frames` at `since` ms.
fn pick(frames: &[Vec<f32>], since: f32) -> Option<&[f32]> {
    let at = ((since / STEP_MS) as usize).min(frames.len().saturating_sub(1));
    frames.get(at).map(Vec::as_slice)
}

/// The pointer's wake, as a sign: an arrow that crosses the popup and the bow wave it leaves
/// behind, two arcs opening backwards and a fainter echo. It does not follow Wake strength or Wake
/// width: it says what the settings are about, the presets show how they differ.
fn wake_glyph(s: f32, t: &Tokens) -> AnyElement {
    let c = &t.colors;
    let wave = alpha_hsla(c.primary_400, 0.9);
    let echo = alpha_hsla(c.primary_400, 0.45);
    let arrow = c.text;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let at =
                |x: f32, y: f32| point(bounds.origin.x + px(x * s), bounds.origin.y + px(y * s));
            // The bow wave: from just behind the tip, two arcs that open backwards.
            let arcs = |back: f32, spread: f32, color: Hsla, window: &mut gpui::Window| {
                let mut line = PathBuilder::stroke(px(1.));
                line.move_to(at(29. - back, 25. - spread));
                line.curve_to(
                    at(30. - back * 0.35, 25.),
                    at(30. - back * 0.6, 25. - spread * 0.2),
                );
                line.curve_to(
                    at(29. - back, 25. + spread),
                    at(30. - back * 0.6, 25. + spread * 0.2),
                );
                if let Ok(path) = line.build() {
                    window.paint_path(path, color);
                }
            };
            arcs(9., 4., wave, window);
            arcs(15., 5.5, echo, window);
            // The arrow, its tip ahead of the wave, pointing the way it goes.
            let mut glyph = PathBuilder::fill();
            glyph.move_to(at(31., 21.5));
            glyph.line_to(at(36., 25.));
            glyph.line_to(at(33.2, 25.4));
            glyph.line_to(at(34.4, 28.));
            glyph.line_to(at(33.3, 28.5));
            glyph.line_to(at(32.1, 25.9));
            glyph.line_to(at(30.4, 27.6));
            glyph.close();
            if let Ok(path) = glyph.build() {
                window.paint_path(path, arrow);
            }
        },
    )
    .absolute()
    .left(px(0.))
    .top(px(0.))
    .size_full()
    .into_any_element()
}

/// The surface: a closed path through `points`, filled and edged.
fn surface(points: Vec<(f32, f32)>, fill: Hsla, edge: Hsla) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let Some(&first) = points.first() else {
                return;
            };
            let at = |p: (f32, f32)| point(bounds.origin.x + px(p.0), bounds.origin.y + px(p.1));
            let mut solid = PathBuilder::fill();
            let mut line = PathBuilder::stroke(px(1.));
            solid.move_to(at(first));
            line.move_to(at(first));
            for &p in &points[1..] {
                solid.line_to(at(p));
                line.line_to(at(p));
            }
            solid.close();
            line.close();
            if let Ok(path) = solid.build() {
                window.paint_path(path, fill);
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, edge);
            }
        },
    )
    .absolute()
    .left(px(0.))
    .top(px(0.))
    .w(px(W))
    .h(px(H))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use loof_style::DockLiquid;

    use super::*;

    const KINDS: [DockLiquid; 3] = [DockLiquid::Water, DockLiquid::Honey, DockLiquid::Mercury];

    #[test]
    fn measure() {
        for kind in KINDS {
            let scene = PopupScene::of(kind, 1.);
            eprintln!("{kind:?}: swing {:?}", scene.swing(0.15));
        }
    }

    #[test]
    fn the_card_of_a_popup_opens_rings_calms_leaves_and_comes_back() {
        for kind in KINDS {
            let scene = PopupScene::of(kind, 1.);
            let total = scene.demo_ms();
            assert!(total > 0. && total < 3_500., "{kind:?} {total}");
            // Not there before the trigger is used.
            assert!(scene.at(0.).is_none());
            // Opening: smaller and fading in.
            let (opening, _) = scene.at(ENTER_LEAD_MS + 20.).expect("opening");
            assert!(opening.scale < 1. && opening.opacity < 1.);
            // Held, whole.
            let (held, outline) = scene.at(ENTER_LEAD_MS + 180. + 1_000.).expect("held");
            assert_eq!((held.scale, held.opacity), (1., 1.));
            assert!(outline.is_some());
            // Gone after it left, back at the end.
            assert!(scene.at(total - RETURN_MS - 100.).is_none());
            assert_eq!(scene.at(total).map(|(pose, _)| pose.opacity), Some(1.));
        }
    }

    #[test]
    fn nothing_moves_without_amount() {
        let still = PopupScene::of(DockLiquid::Water, 0.);
        assert_eq!(still.demo_ms(), 0.);
        assert!(still.at(500.).is_none());
    }
}
