//! The scenes of the animated previews of Effects: one Dock icon on the
//! card, which plays the animation the card stands for with the very poses the Dock draws
//! (`loof_style::motion`), at the intensity, the duration and the colour set on the page. The
//! preview shows the effect alone: no neighbouring icon, no focus indicator, no open-window dot, no
//! window. The six situations of Dock app response (Launch, Focus, Close, Unpin, Ungroup, Attention) use
//! the same scene.
//!
//! # The scene
//!
//! A single icon, sitting on a baseline as it does on the edge of the screen (a hop or a rise goes
//! up from it, a click sinks it toward it):
//!
//! | Case    | The icon                                                            | At the end            |
//! | ------- | ------------------------------------------------------------------- | --------------------- |
//! | Launch  | plays the animation while it waits for its window, ends the cycle   | at rest               |
//! |         | under way when the window shows (not drawn), then lands             |                       |
//! | Focus   | a click lands: it answers (sinks, swells, lights up, lifts, rings)   | at rest               |
//! | Close   | its window closes: it answers (shrinks, dims, sinks, dissolves, dot) | at rest               |
//! | Unpin   | it is dragged off and released: it vanishes                         | gone                  |
//! | Ungroup | a group tile of four icons is dragged off and released: it vanishes | gone                  |
//! | Attention | its application asks for attention: it glows, swells, hops, rings, shakes, breathes or blinks, as long as the demonstration lasts | a steady mark (reduced motion) or at rest |
//!
//! The indicator of focus does not slide here (Follow is a situation of its own, that the user
//! may have turned off, and it moves the indicator, not an icon): the previews show what the icon
//! does, not what the Dock around it does.
//!
//! # The timeline of a demonstration
//!
//! [`Scene::frame`]: the icon rests, the gesture plays, and the demonstration is over when the
//! animation is. An Unpin or an Ungroup then holds the empty place, and the icon comes back (a short
//! fade). A choice with no animation (`None`) has no demonstration: its card is a fixed preview
//! (for an Unpin or an Ungroup, the icon only fades, which is not worth a card that plays).
//! Reduced motion shows [`Scene::end`] instead: the final state of the case, in which nothing moves.
//! For Attention that is the steady mark the Dock draws then (a steady halo, or a steady dot):
//! attention carries information, so it is never shown by nothing. An attention demonstration lasts
//! whole cycles of its period (at least [`ATTENTION_DEMO_MS`]), so that it ends where it began, at rest.
//!
//! # As the Dock
//!
//! A ring (Ripple, Orbit) goes as far as the room it has in the Dock: half the gap between two
//! icons, or the free space to the edge of the capsule, if that is less ([`motion::ring_room`], the
//! rule of the Dock's own theme), so that the preview draws the ring the Dock draws. The blur of the
//! halo of a Pulse follows the intensity ([`motion::Response::halo_blur`]).

use gpui::{AnyElement, Hsla, Pixels, Rgba, canvas, div, point, prelude::*, px, size};
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, mix_hsla};
use loof_gpui_kit::transformed::Tilted;
use loof_style::motion::{self, LaunchPose, Piece, Pose, Response, Stroke, Subject, Tint};
use loof_style::{
    AttentionAnimation, CloseAnimation, FocusAnimation, LaunchAnimation, UngroupAnimation,
    UnpinAnimation,
};

// ---------------------------------------------------------------------------------------------
// The timeline of a demonstration
// ---------------------------------------------------------------------------------------------

/// The case rests this long before its gesture, in milliseconds: the eye finds the icon first.
const LEAD_MS: f32 = 250.;
/// An Unpin or an Ungroup holds the empty place this long, in milliseconds.
const HOLD_MS: f32 = 550.;
/// The icon of an Unpin or an Ungroup comes back over this long, in milliseconds.
const TAIL_MS: f32 = 200.;
/// A launch waits for its window at least this long, in milliseconds, so that the animation plays
/// more than once: twice its cycle and a bit. (Whenever the window appears, the icon goes on to the
/// end of the cycle under way and plays two at least: [`Scene::launch_end_ms`].)
const WAIT_MIN_MS: f32 = 2_400.;
const WAIT_MAX_MS: f32 = 5_000.;
const WAIT_CYCLES: f32 = 2.2;
/// An attention demonstration lasts whole cycles of its period, and at least this long, in
/// milliseconds: two beats of the default period, enough to read a halo, a hop or a shake.
const ATTENTION_DEMO_MS: f32 = 2_000.;

/// The animation a card demonstrates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anim {
    Launch(LaunchAnimation),
    Focus(FocusAnimation),
    Close(CloseAnimation),
    Unpin(UnpinAnimation),
    Ungroup(UngroupAnimation),
    Attention(AttentionAnimation),
}

impl Anim {
    /// What the icon of the preview is: a group tile to ungroup, else an application.
    pub fn tile(self) -> Tile {
        match self {
            Self::Ungroup(_) => Tile::Group,
            _ => Tile::App,
        }
    }

    /// The choice that animates nothing (`None`): its card has no demonstration.
    pub fn is_none(self) -> bool {
        matches!(
            self,
            Self::Launch(LaunchAnimation::None)
                | Self::Focus(FocusAnimation::None)
                | Self::Close(CloseAnimation::None)
                | Self::Unpin(UnpinAnimation::None)
                | Self::Ungroup(UngroupAnimation::None)
                | Self::Attention(AttentionAnimation::None)
        )
    }

    /// Does the icon vanish (it is gone at the end, and comes back for the next demonstration)?
    fn vanishes(self) -> bool {
        matches!(self, Self::Unpin(animation) if animation != UnpinAnimation::None)
            || matches!(self, Self::Ungroup(animation) if animation != UngroupAnimation::None)
    }
}

/// What the icon of the preview is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    /// An application: a rounded icon.
    App,
    /// A group: a frame holding four small icons.
    Group,
}

/// What the preview shows at an instant: the icon, and nothing around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// The launch of the icon: how far from the screen edge, how much larger, the halo, the ring.
    /// (A Glow of Attention draws its halo here too.)
    pub pose: LaunchPose,
    /// The blur radius of the halo, in px (it follows the intensity for a Pulse, it is the radius
    /// set for a Glow).
    pub halo: f32,
    /// Opacity of the dot a Badge dot draws on a corner of the icon, in [0, 1].
    pub dot: f32,
    /// How the icon answers a focus taken or a window closed: moved, resized, dimmed, lit up,
    /// dissolved, turned into a dot, or ringed.
    pub answer: Pose,
    /// How present the icon is, in [0, 1]: it is gone once unpinned.
    pub present: f32,
    /// What an unpin or an ungroup draws in place of the icon, around its centre.
    pub pieces: Vec<Piece>,
}

impl Frame {
    /// The icon at rest.
    fn base() -> Self {
        Self {
            pose: LaunchPose::default(),
            halo: 0.,
            dot: 0.,
            answer: Pose::REST,
            present: 1.,
            pieces: Vec::new(),
        }
    }
}

impl Default for Frame {
    /// An icon at rest, and nothing happens to it (a value this version does not know).
    fn default() -> Self {
        Self::base()
    }
}

/// What a preview needs from the page: the Effect's numbers and colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// Scales every travel and size, and how far the particles of an Unpin travel.
    pub intensity: f32,
    /// The reference cycle, common to every situation (an Unpin takes 520/600 of it).
    pub duration_ms: f32,
    /// The colour of the halo, the ring, the arc, the smoke, the sparks and the shards.
    pub color: Rgba,
    /// Unpin and Ungroup: how many puffs, embers, sparks or shards.
    pub particles: u32,
    /// Unpin and Ungroup: how far the particles travel from the icon, in px, before the intensity
    /// multiplies it.
    pub spread: f32,
    /// Attention: the colour of the halo, the ring and the dot (primary-200, the call), the period of
    /// the animation in milliseconds and the blur radius of a Glow, in px.
    pub attention_color: Rgba,
    pub attention_period_ms: f32,
    pub attention_glow: f32,
}

impl Tuning {
    /// The tuning of Dock app response.
    pub fn response(intensity: f32, duration_ms: f32, color: Rgba) -> Self {
        Self {
            intensity,
            duration_ms,
            color,
            particles: 7,
            spread: 30.,
            attention_color: color,
            attention_period_ms: motion::ATTENTION_PERIOD_MS,
            attention_glow: 13.,
        }
    }

    /// The same, with the colour, the period and the glow radius of Attention.
    pub fn attention(mut self, color: Rgba, period_ms: f32, glow: f32) -> Self {
        self.attention_color = color;
        self.attention_period_ms = period_ms;
        self.attention_glow = glow;
        self
    }
}

/// A demonstration: an animation at a tuning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene {
    pub anim: Anim,
    pub tuning: Tuning,
    pub response: Response,
}

fn fade(elapsed: f32, start: f32, length: f32) -> f32 {
    motion::ease_out(((elapsed - start) / length.max(1.)).clamp(0., 1.))
}

impl Scene {
    pub fn new(anim: Anim, tuning: &Tuning) -> Self {
        Self {
            anim,
            tuning: *tuning,
            response: Response::new(tuning.intensity, tuning.duration_ms).within(ring_room()),
        }
    }

    /// How long a launch waits for its window, in milliseconds.
    fn wait_ms(&self, preset: LaunchAnimation) -> f32 {
        (WAIT_CYCLES * self.response.cycle_ms(preset)).clamp(WAIT_MIN_MS, WAIT_MAX_MS)
    }

    /// When the gesture of the case lands (the window appears, the click, the closing window, the
    /// release of the icon, the application that begins to ask for attention), in milliseconds.
    pub fn gesture_ms(&self) -> f32 {
        match self.anim {
            Anim::Launch(preset) => self.wait_ms(preset),
            _ => LEAD_MS,
        }
    }

    /// How long a cycle of the attention animation lasts, in milliseconds (the period, or a beat and
    /// its rest if that is longer).
    fn attention_cycle_ms(&self, animation: AttentionAnimation) -> f32 {
        self.response
            .attention_cycle_ms(animation, self.tuning.attention_period_ms)
    }

    /// How long an attention demonstration plays after it begins: whole cycles, so that it ends where
    /// it began, at least [`ATTENTION_DEMO_MS`].
    fn attention_play_ms(&self, animation: AttentionAnimation) -> f32 {
        let cycle = self.attention_cycle_ms(animation).max(1.);
        (ATTENTION_DEMO_MS / cycle).ceil().max(1.) * cycle
    }

    /// When the icon of a launch of `preset` starts to settle, in milliseconds: the window does not
    /// cut the animation, which ends the cycle under way and plays two at least (as the Dock does,
    /// [`Response::launch_end_ms`]).
    pub fn launch_end_ms(&self, preset: LaunchAnimation) -> f32 {
        self.response.launch_end_ms(preset, self.wait_ms(preset))
    }

    /// How long the gesture takes to play out once it landed, in milliseconds.
    fn after_ms(&self) -> f32 {
        match self.anim {
            // The icon may still be finishing its cycle when the window shows.
            Anim::Launch(preset) => {
                (self.launch_end_ms(preset) + motion::LAND_MS - self.gesture_ms()).max(0.)
            }
            Anim::Focus(animation) => self.response.focus_ms(animation),
            Anim::Close(animation) => self.response.close_ms(animation),
            Anim::Unpin(_) | Anim::Ungroup(_) => self.response.unpin_ms().max(1.),
            Anim::Attention(animation) => self.attention_play_ms(animation),
        }
    }

    /// The whole demonstration, in milliseconds: nothing for a choice that animates nothing (its
    /// card is a fixed preview), the length of the animation otherwise, and for an icon that
    /// vanishes the empty place held and the icon coming back.
    pub fn demo_ms(&self) -> f32 {
        if self.anim.is_none() {
            return 0.;
        }
        let played = self.gesture_ms() + self.after_ms();
        if self.anim.vanishes() {
            played + HOLD_MS + TAIL_MS
        } else {
            played
        }
    }

    /// The icon before the gesture and after the demonstration.
    pub fn rest(&self) -> Frame {
        Frame::base()
    }

    /// The image of a tile that does not play: the icon at rest, except for an Attention, whose
    /// tile shows the steady mark of its variant (what reduced motion shows, [`Scene::end`]) so that
    /// the tiles are told apart before the pointer reaches them.
    pub fn still(&self) -> Frame {
        match self.anim {
            Anim::Attention(_) => self.end(),
            _ => self.rest(),
        }
    }

    /// The icon at the end of the case, where nothing moves: the final state, which reduced motion
    /// shows. The icon is at rest (Launch, Focus, Close), or gone (Unpin, Ungroup). For Attention
    /// it is the steady mark the Dock draws when nothing may move: a steady halo, or a steady dot for
    /// a Badge dot (none for None).
    pub fn end(&self) -> Frame {
        let mut frame = Frame::base();
        if self.anim.vanishes() {
            frame.present = 0.;
        }
        if let Anim::Attention(animation) = self.anim {
            let still = motion::attention_still(animation.drawn(ring_room(), true));
            frame.pose.glow = still.glow;
            frame.halo = if still.glow > 0. {
                self.tuning.attention_glow
            } else {
                0.
            };
            frame.dot = still.dot;
        }
        frame
    }

    /// The icon `elapsed_ms` into the demonstration.
    pub fn frame(&self, elapsed_ms: f32) -> Frame {
        let total = self.demo_ms();
        if elapsed_ms < 0. || elapsed_ms >= total {
            return self.rest();
        }
        let since = elapsed_ms - self.gesture_ms();
        match self.anim {
            Anim::Launch(preset) => {
                // Waiting up to the window, the cycle under way going on to its end, two at least,
                // then settling toward rest.
                let pose = self
                    .response
                    .launch_frame(preset, elapsed_ms, Some(self.launch_end_ms(preset)))
                    .unwrap_or_default();
                Frame {
                    // The halo blurs with the intensity, as the Dock's: only a Pulse has one.
                    halo: if pose.glow > 0. {
                        self.response.halo_blur()
                    } else {
                        0.
                    },
                    pose,
                    ..Frame::base()
                }
            }
            Anim::Focus(animation) => Frame {
                answer: self.response.focus(animation, since),
                ..Frame::base()
            },
            Anim::Close(animation) => Frame {
                answer: self.response.close(animation, since, true),
                ..Frame::base()
            },
            Anim::Attention(animation) => {
                // Nothing before the application asks; the pose repeats every cycle after.
                if since < 0. {
                    return Frame::base();
                }
                let told =
                    self.response
                        .attention(animation, since, self.tuning.attention_period_ms);
                Frame {
                    pose: LaunchPose {
                        glow: told.glow,
                        ..LaunchPose::default()
                    },
                    halo: if told.glow > 0. {
                        self.tuning.attention_glow
                    } else {
                        0.
                    },
                    dot: told.dot,
                    answer: told.pose,
                    ..Frame::base()
                }
            }
            Anim::Unpin(_) | Anim::Ungroup(_) => {
                let progress = since / self.after_ms();
                let released = since >= 0.;
                let playing = released && progress < 1.;
                // The icon comes back over the last [`TAIL_MS`].
                let back = fade(elapsed_ms, total - TAIL_MS, TAIL_MS);
                Frame {
                    present: if !released {
                        1.
                    } else if elapsed_ms < total - TAIL_MS {
                        0.
                    } else {
                        back
                    },
                    pieces: if playing {
                        self.pieces(progress)
                    } else {
                        Vec::new()
                    },
                    ..Frame::base()
                }
            }
        }
    }

    /// The pieces of an unpin or an ungroup at `progress`, around the centre of the icon.
    fn pieces(&self, progress: f32) -> Vec<Piece> {
        let vanishing = self.response.vanishing(
            (ICON / 2., ICON / 2.),
            ICON,
            self.tuning.particles,
            self.tuning.spread,
        );
        match self.anim {
            Anim::Unpin(preset) => motion::unpin_pieces(preset, progress, &vanishing),
            Anim::Ungroup(preset) => {
                motion::ungroup_pieces(preset, progress, GROUP_CELLS, &vanishing)
            }
            _ => Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The icon
// ---------------------------------------------------------------------------------------------

/// The side of an icon, in px: that of a Dock icon.
const ICON: f32 = 32.;
/// Its corner radius, in px.
const RADIUS: f32 = 8.;
/// The space between two icons in the Dock, in px: that of the mockup's Dock. Only the room it
/// leaves to a ring is kept here ([`ring_room`]).
const GAP: f32 = 20.;
/// The free space between an icon and the edge of the capsule of the Dock, in px (the mockup's
/// Dock): the other bound of a ring ([`ring_room`]).
const EDGE: f32 = 6.;
/// The free space under the icon at rest, in px, inside the frame of the preview: a click sinks it
/// and a ring spreads under it. The icon is anchored to its baseline as the Dock's is to the edge
/// of the screen, the free height above it being that of a Bounce at the highest intensity.
const BELOW: f32 = 12.;
/// The cells of a group tile.
const GROUP_CELLS: usize = 4;

/// How far a ring may go from the icon: what it has in the Dock, the half of the gap to a neighbour
/// or the free space to the edge of the capsule, whichever is less (so that the preview draws the
/// ring the Dock draws).
pub fn ring_room() -> f32 {
    motion::ring_room(GAP / 2., EDGE)
}

/// The face of the neutral icon `side` px wide: a rounded square with a glyph, so that the preview
/// reads as a Dock icon without naming an application.
fn face(side: f32, tone: Hsla, ink: Hsla) -> gpui::Div {
    let k = side / ICON;
    let part = |x: f32, y: f32, w: f32, h: f32| {
        div()
            .absolute()
            .left(px(x * k))
            .top(px(y * k))
            .w(px(w * k))
            .h(px(h * k))
            .rounded_full()
            .bg(ink)
    };
    div()
        .relative()
        .size(px(side))
        .rounded(px(RADIUS * k))
        .bg(tone)
        .children([
            part(10.2, 15.35, 1.6, 5.3),
            part(15.2, 11.35, 1.6, 9.3),
            part(20.2, 13.35, 1.6, 7.3),
        ])
}

/// The neutral icon `side` px wide, as the other previews of Settings draw it.
pub fn neutral_icon(side: f32, t: &Tokens) -> gpui::Div {
    let tones = Tones::of(t);
    face(side, tones.answering, tones.ink)
}

/// The tones of the neutral icon and of the cells of a group.
struct Tones {
    answering: Hsla,
    cells: [Hsla; GROUP_CELLS],
    ink: Hsla,
}

impl Tones {
    fn of(t: &Tokens) -> Self {
        let c = &t.colors;
        Self {
            answering: mix_hsla(c.text_muted, 30., c.raised),
            cells: [
                mix_hsla(c.text_muted, 32., c.raised),
                mix_hsla(c.text_muted, 22., c.raised),
                mix_hsla(c.text_muted, 26., c.raised),
                mix_hsla(c.text_muted, 36., c.raised),
            ],
            ink: alpha_hsla(c.text_strong, 0.72),
        }
    }
}

fn tinted(accent: Rgba, tint: Tint, opacity: f32) -> Hsla {
    let color = match tint {
        Tint::Effect => accent,
        Tint::White => Rgba {
            r: 1.,
            g: 1.,
            b: 1.,
            a: 1.,
        },
        Tint::Flame(index) => {
            let flame = motion::FLAMES[index % motion::FLAMES.len()];
            Rgba {
                r: flame.r,
                g: flame.g,
                b: flame.b,
                a: flame.a,
            }
        }
    };
    Rgba {
        a: color.a * opacity.clamp(0., 1.),
        ..color
    }
    .into()
}

/// The neutral icon, drawn `side` wide where a piece of a pose shows the icon that leaves.
fn icon_picture(side: f32, tones: &Tones) -> gpui::Div {
    face(side, tones.answering, tones.ink)
}

/// The tile of a group: a frame holding four small icons.
fn group_tile(side: f32, tones: &Tones, t: &Tokens) -> gpui::Div {
    let c = &t.colors;
    let mut tile = div()
        .relative()
        .size(px(side))
        .rounded(px(side * 0.22))
        .border(px(1.5))
        .border_color(c.border)
        .bg(alpha_hsla(c.raised, 0.6));
    let mini = side * 0.42;
    for (index, tone) in tones.cells.iter().enumerate() {
        let (x, y) = motion::group_cell(index, GROUP_CELLS, side);
        tile = tile.child(
            div()
                .absolute()
                // The cells are placed from the centre of the tile (inside its border).
                .left(px(side / 2. - 1.5 + x - mini / 2.))
                .top(px(side / 2. - 1.5 + y - mini / 2.))
                .size(px(mini))
                .rounded(px(mini * 0.28))
                .bg(*tone),
        );
    }
    tile
}

/// The element of one piece of the pose of an unpin or an ungroup, around the centre of the middle
/// icon.
fn piece(piece: &Piece, accent: Rgba, tones: &Tones) -> AnyElement {
    match *piece {
        Piece::Dot {
            x,
            y,
            radius,
            tint,
            alpha,
        } => div()
            .absolute()
            .left(px(x - radius))
            .top(px(y - radius))
            .size(px(2. * radius))
            .rounded_full()
            .bg(tinted(accent, tint, alpha))
            .into_any_element(),
        Piece::Bar {
            x,
            y,
            length,
            thick,
            angle,
            tint,
            alpha,
        } => div()
            .absolute()
            .left(px(x - length / 2.))
            .top(px(y - thick / 2.))
            .w(px(length))
            .h(px(thick))
            .child(Tilted::new(
                div()
                    .w(px(length))
                    .h(px(thick))
                    .rounded_full()
                    .bg(tinted(accent, tint, alpha)),
                1.,
                angle.to_degrees(),
            ))
            .into_any_element(),
        Piece::Ring {
            x,
            y,
            radius,
            border,
            tint,
            alpha,
        } => div()
            .absolute()
            .left(px(x - radius))
            .top(px(y - radius))
            .size(px(2. * radius))
            .rounded_full()
            .border(px(border))
            .border_color(tinted(accent, tint, alpha))
            .into_any_element(),
        Piece::Frame {
            x,
            y,
            side,
            radius,
            border,
            tint,
            alpha,
            fill,
        } => div()
            .absolute()
            .left(px(x - side / 2.))
            .top(px(y - side / 2.))
            .size(px(side))
            .rounded(px(radius))
            .border(px(border))
            .border_color(tinted(accent, tint, alpha))
            .bg(tinted(accent, tint, fill))
            .into_any_element(),
        Piece::Picture {
            subject,
            side,
            x,
            y,
            scale,
            tilt,
            opacity,
        } => {
            let picture = match subject {
                Subject::Icon => icon_picture(side, tones),
                Subject::Cell(index) => div()
                    .size(px(side))
                    .rounded(px(side * 0.28))
                    .bg(tones.cells[index % GROUP_CELLS]),
            };
            div()
                .absolute()
                .left(px(x - side / 2.))
                .top(px(y - side / 2.))
                .size(px(side))
                .opacity(opacity.clamp(0., 1.))
                .child(Tilted::new(picture, scale, tilt))
                .into_any_element()
        }
        Piece::Remains {
            x,
            y,
            width,
            height,
            side,
        } => div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .child(
                icon_picture(side, tones)
                    .absolute()
                    .left_0()
                    .top(px(height - side)),
            )
            .into_any_element(),
        Piece::Shard {
            quarter: (qx, qy),
            x,
            y,
            half,
            side,
            tilt,
            opacity,
        } => div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .size(px(half))
            .opacity(opacity.clamp(0., 1.))
            .child(Tilted::new(
                div().size(px(half)).overflow_hidden().child(
                    icon_picture(side, tones)
                        .absolute()
                        .left(px(-qx * half))
                        .top(px(-qy * half)),
                ),
                1.,
                tilt,
            ))
            .into_any_element(),
    }
}

/// The preview at `frame`: the icon alone, in the `tile` it is and the `accent` colour of the
/// Effect, anchored to its baseline in the frame of the card.
pub fn mini(frame: &Frame, tile: Tile, accent: Rgba, t: &Tokens) -> AnyElement {
    let tones = Tones::of(t);
    let tint = |opacity: f32| -> Hsla {
        Rgba {
            a: accent.a * opacity.clamp(0., 1.),
            ..accent
        }
        .into()
    };

    // The icon swells and shrinks from the screen edge (the bottom) and is centred for a Deflate, as
    // the Dock does; the answers lift it (or sink it, a negative lift).
    let answer = &frame.answer;
    let swell = 1. + (frame.pose.grow + answer.grow) / ICON;
    let scale = swell * answer.scale;
    let side = ICON * scale;
    let recentre = ICON * swell * (1. - answer.scale) / 2.;
    // The shake of a Wiggle runs along the Dock.
    let left = (ICON - side) / 2. + answer.slide;
    let bottom = ICON - (frame.pose.lift + answer.lift) - recentre;
    let top = bottom - side;
    // The cell of the icon: where its poses are placed.
    let mut cell = div().relative().flex_none().size(px(ICON));
    if frame.present > 0. && frame.pieces.is_empty() {
        let mut icon = div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .size(px(side))
            .opacity((answer.opacity * frame.present).clamp(0., 1.));
        if frame.pose.glow > 0. && frame.halo > 0. {
            icon = icon.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .size(px(side))
                    .rounded(px(RADIUS * scale))
                    .shadow(vec![gpui::BoxShadow {
                        color: tint(frame.pose.glow),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(frame.halo),
                        spread_radius: px(0.),
                    }]),
            );
        }
        if let Some(ring) = frame.pose.ring.or(answer.ring) {
            icon = icon.child(ring_element(ring, side, RADIUS * scale, accent));
        }
        icon = icon.child(match tile {
            Tile::App => answered_face(side, answer, &tones, t),
            Tile::Group => group_tile(side, &tones, t).into_any_element(),
        });
        if frame.dot > 0. {
            icon = icon.child(attention_dot(side, frame.dot, accent));
        }
        cell = cell.child(icon);
    }
    cell = cell.children(frame.pieces.iter().map(|p| piece(p, accent, &tones)));

    div()
        .size_full()
        .flex()
        .items_end()
        .justify_center()
        .pb(px(BELOW))
        .child(cell)
        .into_any_element()
}

/// The dot a Badge dot draws on the top right corner of an icon `side` px wide, in the colour of the
/// call at `opacity`, with the thin dark outline the Dock gives it (a Dock at the bottom edge).
fn attention_dot(side: f32, opacity: f32, accent: Rgba) -> AnyElement {
    let diameter = (motion::ATTENTION_DOT_SIZE * side).round().max(4.);
    let opacity = opacity.clamp(0., 1.);
    div()
        .absolute()
        .left(px(side - diameter))
        .top(px(0.))
        .size(px(diameter))
        .rounded_full()
        .border(px(1.))
        .border_color(Hsla::from(Rgba {
            r: 0.03,
            g: 0.035,
            b: 0.04,
            a: 0.55 * opacity,
        }))
        .bg(Hsla::from(Rgba {
            a: accent.a * opacity,
            ..accent
        }))
        .into_any_element()
}

/// The icon `side` px wide under the channels of an answer that no transform carries: a
/// white veil (Light up), the tiles of a Dissolve that are gone, a Shrink to dot that turns the
/// icon into the dot of its window (primary-500, as round as `answer.round` says).
fn answered_face(side: f32, answer: &Pose, tones: &Tones, t: &Tokens) -> AnyElement {
    let k = side / ICON;
    let mut layer = div().relative().size(px(side));
    if answer.dissolved > 0. {
        let grid = motion::DISSOLVE_GRID;
        let cell = side / grid as f32;
        for index in 0..grid * grid {
            let tile = motion::dissolve_tile(answer.dissolved, index, side);
            if tile.alpha <= 0.004 {
                continue;
            }
            let (x, y) = ((index % grid) as f32 * cell, (index / grid) as f32 * cell);
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(x + tile.dx))
                    .top(px(y + tile.dy))
                    .size(px(cell))
                    .overflow_hidden()
                    .opacity(tile.alpha)
                    .child(
                        icon_picture(side, tones)
                            .absolute()
                            .left(px(-x))
                            .top(px(-y)),
                    ),
            );
        }
    } else {
        // The ink gives way to the dot as the icon collapses.
        let face = icon_picture(side, tones).opacity((1. - answer.collapse * 1.6).clamp(0., 1.));
        layer = layer.child(face);
    }
    if answer.collapse > 0. {
        let radius = (RADIUS + (ICON / 2. - RADIUS) * answer.round.clamp(0., 1.)) * k;
        layer = layer.child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .size(px(side))
                .rounded(px(radius))
                .bg(alpha_hsla(
                    t.colors.primary_500,
                    answer.collapse.clamp(0., 1.),
                )),
        );
    }
    if answer.veil > 0. {
        layer = layer.child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .size(px(side))
                .rounded(px(RADIUS * k))
                .bg(Hsla::from(Rgba {
                    r: 1.,
                    g: 1.,
                    b: 1.,
                    a: answer.veil.clamp(0., 1.),
                })),
        );
    }
    layer.into_any_element()
}

/// The ring a launch draws around the icon: one bordered outline for a Ripple, a chain of small
/// round quads along the outline for an Orbit, as the Dock draws them (the geometry is
/// [`motion::ring_stroke`]).
fn ring_element(ring: motion::Ring, side: f32, radius: f32, accent: Rgba) -> AnyElement {
    let tint = move |opacity: f32| -> Hsla {
        Rgba {
            a: accent.a * opacity.clamp(0., 1.),
            ..accent
        }
        .into()
    };
    match motion::ring_stroke(ring, side, radius) {
        Stroke::Outline {
            left,
            top,
            side,
            radius,
            border,
        } => div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .size(px(side))
            .rounded(px(radius))
            .border(px(border))
            .border_color(tint(ring.opacity))
            .into_any_element(),
        Stroke::Marks { diameter, marks } => canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                for mark in &marks {
                    window.paint_quad(
                        gpui::fill(
                            gpui::Bounds::new(
                                point(
                                    bounds.origin.x + px(mark.x - diameter / 2.),
                                    bounds.origin.y + px(mark.y - diameter / 2.),
                                ),
                                size(px(diameter), px(diameter)),
                            ),
                            tint(mark.alpha),
                        )
                        .corner_radii(Pixels::from(diameter / 2.)),
                    );
                }
            },
        )
        .absolute()
        .left_0()
        .top_0()
        .size(px(side))
        .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tuning(intensity: f32, duration_ms: f32) -> Tuning {
        Tuning::response(
            intensity,
            duration_ms,
            Rgba {
                r: 0.78,
                g: 0.53,
                b: 0.83,
                a: 1.,
            },
        )
    }

    fn launch(preset: LaunchAnimation, intensity: f32, duration_ms: f32) -> Scene {
        Scene::new(Anim::Launch(preset), &tuning(intensity, duration_ms))
    }

    fn bounce(intensity: f32, duration_ms: f32) -> Scene {
        launch(LaunchAnimation::Bounce, intensity, duration_ms)
    }

    fn press(duration_ms: f32) -> Scene {
        Scene::new(Anim::Focus(FocusAnimation::Press), &tuning(1., duration_ms))
    }

    fn deflate() -> Scene {
        Scene::new(Anim::Close(CloseAnimation::Deflate), &tuning(1., 600.))
    }

    fn unpin(preset: UnpinAnimation) -> Scene {
        Scene::new(Anim::Unpin(preset), &tuning(1., 600.))
    }

    const LAUNCHES: [LaunchAnimation; 6] = [
        LaunchAnimation::Bounce,
        LaunchAnimation::Pulse,
        LaunchAnimation::Rise,
        LaunchAnimation::Ripple,
        LaunchAnimation::Orbit,
        LaunchAnimation::None,
    ];

    const FOCUSES: [FocusAnimation; 6] = [
        FocusAnimation::Press,
        FocusAnimation::Pulse,
        FocusAnimation::LightUp,
        FocusAnimation::Lift,
        FocusAnimation::Ripple,
        FocusAnimation::None,
    ];
    const CLOSES: [CloseAnimation; 6] = [
        CloseAnimation::Deflate,
        CloseAnimation::Fade,
        CloseAnimation::ShrinkToDot,
        CloseAnimation::Sink,
        CloseAnimation::Dissolve,
        CloseAnimation::None,
    ];
    const UNPINS: [UnpinAnimation; 8] = [
        UnpinAnimation::Fade,
        UnpinAnimation::Poof,
        UnpinAnimation::Burn,
        UnpinAnimation::Zap,
        UnpinAnimation::Pop,
        UnpinAnimation::Swirl,
        UnpinAnimation::Shatter,
        UnpinAnimation::None,
    ];
    const UNGROUPS: [UngroupAnimation; 5] = [
        UngroupAnimation::Dislock,
        UngroupAnimation::Burst,
        UngroupAnimation::Fade,
        UngroupAnimation::Zap,
        UngroupAnimation::None,
    ];
    const ATTENTIONS: [AttentionAnimation; 8] = [
        AttentionAnimation::Glow,
        AttentionAnimation::Pulse,
        AttentionAnimation::Bounce,
        AttentionAnimation::Ring,
        AttentionAnimation::Wiggle,
        AttentionAnimation::Breathe,
        AttentionAnimation::Dot,
        AttentionAnimation::None,
    ];

    fn attention(animation: AttentionAnimation, period_ms: f32) -> Scene {
        let t = tuning(1., 600.).attention(
            Rgba {
                r: 0.85,
                g: 0.72,
                b: 0.87,
                a: 1.,
            },
            period_ms,
            13.,
        );
        Scene::new(Anim::Attention(animation), &t)
    }

    /// Every scene of the page, for the tests that hold for all of them.
    fn every_scene() -> Vec<Scene> {
        let t = tuning(1., 600.);
        let mut scenes: Vec<Scene> = LAUNCHES
            .into_iter()
            .map(|preset| Scene::new(Anim::Launch(preset), &t))
            .collect();
        scenes.extend(FOCUSES.into_iter().map(|a| Scene::new(Anim::Focus(a), &t)));
        scenes.extend(CLOSES.into_iter().map(|a| Scene::new(Anim::Close(a), &t)));
        scenes.extend(UNPINS.into_iter().map(|a| Scene::new(Anim::Unpin(a), &t)));
        scenes.extend(
            UNGROUPS
                .into_iter()
                .map(|a| Scene::new(Anim::Ungroup(a), &t)),
        );
        scenes.extend(
            ATTENTIONS
                .into_iter()
                .map(|a| Scene::new(Anim::Attention(a), &t)),
        );
        scenes
    }

    #[test]
    fn a_preview_shows_the_icon_alone_and_it_starts_at_rest() {
        // The frame has nothing but the icon's own poses: no neighbour, no focus indicator, no
        // open-window dot. Every case starts from the icon at rest.
        for scene in every_scene() {
            let start = scene.frame(0.);
            assert_eq!(scene.rest(), Frame::default(), "{:?}", scene.anim);
            assert_eq!(start.present, 1., "{:?}", scene.anim);
            assert!(start.pieces.is_empty() && start.answer.at_rest());
            // (A ring or an arc starts to spread at once: only the icon's own pose is at rest.)
            assert!(start.pose.lift == 0. && start.pose.grow == 0.);
        }
    }

    /// A tile at rest shows the icon at rest, except an Attention, which shows the steady mark of its
    /// variant: a halo, a dot, or nothing for None.
    #[test]
    fn at_rest_only_an_attention_tile_shows_its_steady_mark() {
        for scene in every_scene() {
            match scene.anim {
                Anim::Attention(_) => assert_eq!(scene.still(), scene.end(), "{:?}", scene.anim),
                _ => assert_eq!(scene.still(), Frame::default(), "{:?}", scene.anim),
            }
        }
        let still = |animation| attention(animation, 1_100.).still();
        assert_ne!(
            still(AttentionAnimation::Dot),
            still(AttentionAnimation::Pulse)
        );
        assert_ne!(
            still(AttentionAnimation::Pulse),
            still(AttentionAnimation::None)
        );
        assert_eq!(still(AttentionAnimation::None), Frame::default());
    }

    #[test]
    fn a_launch_plays_while_it_waits_for_its_window_then_the_icon_lands() {
        let bounce = bounce(1., 600.);
        assert_eq!(bounce.frame(0.), bounce.rest());
        let waiting = bounce.frame(150.);
        assert!(waiting.pose.lift > 5., "mid-hop: {}", waiting.pose.lift);
        // The window appears (it is not drawn): the cycle under way goes on to its end.
        let wait = bounce.gesture_ms();
        assert!(bounce.frame(wait - 1.).pose.lift >= 0.);
        // The demonstration is over when the icon has landed: nothing is held after it.
        let landed = bounce.launch_end_ms(LaunchAnimation::Bounce) + motion::LAND_MS;
        assert!(bounce.demo_ms() >= landed - 1e-2);
        assert!(bounce.frame(bounce.demo_ms() - 1.).pose.at_rest());
        assert_eq!(bounce.frame(bounce.demo_ms()), bounce.rest());
        assert_eq!(bounce.end(), bounce.rest());
    }

    #[test]
    fn the_window_does_not_cut_a_launch_the_cycle_ends_then_the_icon_lands() {
        for preset in LAUNCHES.into_iter().filter(|p| *p != LaunchAnimation::None) {
            for duration in [300., 600., 1_500.] {
                let scene = launch(preset, 1., duration);
                let (gesture, end) = (scene.gesture_ms(), scene.launch_end_ms(preset));
                let cycle = scene.response.cycle_ms(preset);
                // The window shows before the icon is done, by less than a cycle.
                assert!(
                    end >= gesture - 1e-2 && end - gesture < cycle + 1e-2,
                    "{preset:?} {duration}: {gesture} {end}"
                );
                // Two cycles at least (a Rise counts them after its rise).
                let rise = if preset == LaunchAnimation::Rise {
                    scene.response.rise_ms()
                } else {
                    0.
                };
                assert!(end >= rise + 2. * cycle - 1e-2, "{preset:?} {duration}");
                // The icon is back at rest once it landed, and the demonstration lasts for that.
                let landed = end + motion::LAND_MS;
                assert!(scene.frame(landed + 1.).pose.at_rest(), "{preset:?}");
                assert!(scene.demo_ms() >= landed - 1e-2, "{preset:?}");
                // It does not stop the moment the window appears (but for the ones that come to
                // rest at the end of the cycle).
                if end - gesture > 20. {
                    assert!(
                        !scene.frame(gesture + 10.).pose.at_rest(),
                        "{preset:?} {duration}: still playing 10 ms after the window"
                    );
                }
            }
        }
        // A Bounce at 600 ms hops 2 400 ms: the window shows at the end of a hop, nothing to finish.
        let bounce = bounce(1., 600.);
        assert_eq!(bounce.launch_end_ms(LaunchAnimation::Bounce), 2_400.);
        // A Rise (300 ms rise, 1.2 s cycles): the window shows at 2 640 ms, the second breath ends
        // at 2 700 ms; the icon lands at 2 820 ms.
        let rise = launch(LaunchAnimation::Rise, 1., 600.);
        assert_eq!(rise.gesture_ms(), 2_640.);
        assert!((rise.launch_end_ms(LaunchAnimation::Rise) - 2_700.).abs() < 1e-2);
        assert!(!rise.frame(2_640. + 40.).pose.at_rest());
    }

    #[test]
    fn a_launch_demonstration_shows_every_variant_moving() {
        for preset in LAUNCHES.into_iter().filter(|p| *p != LaunchAnimation::None) {
            let scene = launch(preset, 1., 600.);
            let moved = (0..40).any(|step| !scene.frame(step as f32 * 60.).pose.at_rest());
            assert!(moved, "{preset:?} shows something");
        }
    }

    #[test]
    fn a_choice_that_animates_nothing_has_no_demonstration_and_its_card_is_fixed() {
        // Nothing moves and nothing around the icon answers in its place: a still card, which
        // plays nothing (a zero length is a fixed preview, `PreviewChoice::demo`).
        for scene in every_scene().into_iter().filter(|s| s.anim.is_none()) {
            assert_eq!(scene.demo_ms(), 0., "{:?}", scene.anim);
            assert_eq!(scene.frame(100.), scene.rest(), "{:?}", scene.anim);
        }
        // The others do play.
        for scene in every_scene().into_iter().filter(|s| !s.anim.is_none()) {
            assert!(scene.demo_ms() > 0., "{:?}", scene.anim);
        }
    }

    #[test]
    fn reduced_motion_shows_the_final_state_of_each_case_and_nothing_between() {
        // Launch, Focus and Close: the icon at rest, whatever the animation. Not a pose caught in
        // the middle of the animation. (Attention is told by a steady mark: its own test.)
        for scene in every_scene()
            .into_iter()
            .filter(|s| !s.anim.vanishes() && !matches!(s.anim, Anim::Attention(_)))
        {
            let end = scene.end();
            assert_eq!(end, Frame::default(), "{:?}", scene.anim);
            assert!(
                end.pose.at_rest() && end.answer.at_rest(),
                "{:?}",
                scene.anim
            );
        }
        // Unpin and Ungroup: the icon is gone.
        for preset in [UnpinAnimation::Fade, UnpinAnimation::Shatter] {
            let end = unpin(preset).end();
            assert_eq!(end.present, 0.);
            assert!(end.pieces.is_empty());
        }
        let ungroup = Scene::new(Anim::Ungroup(UngroupAnimation::Burst), &tuning(1., 600.));
        assert_eq!(ungroup.end().present, 0.);
        assert_eq!(ungroup.anim.tile(), Tile::Group);
        assert_eq!(press(600.).anim.tile(), Tile::App);
    }

    #[test]
    fn the_end_of_a_vanishing_case_is_what_its_demonstration_holds_before_the_icon_returns() {
        let scene = unpin(UnpinAnimation::Poof);
        let held = scene.frame(scene.demo_ms() - TAIL_MS - 1.);
        assert_eq!(held, scene.end());
    }

    #[test]
    fn the_wait_covers_a_few_cycles_but_keeps_a_demonstration_short() {
        for preset in LAUNCHES.into_iter().filter(|p| *p != LaunchAnimation::None) {
            for duration in [300., 600., 1_500.] {
                let scene = launch(preset, 1., duration);
                let wait = scene.gesture_ms();
                assert!(
                    (WAIT_MIN_MS..=WAIT_MAX_MS).contains(&wait),
                    "{preset:?} {duration}"
                );
                // Never so long that the next automatic play would follow without a rest. The icon
                // plays two cycles at least, whenever the window shows: a Rise at the slowest
                // duration (a 0.75 s rise, then two 3 s breaths) is the longest.
                assert!(
                    scene.demo_ms() <= 8_000.,
                    "{preset:?} {duration}: {}",
                    scene.demo_ms()
                );
            }
        }
    }

    #[test]
    fn a_click_sinks_the_icon_and_it_comes_back() {
        let press = press(600.);
        let start = press.frame(0.);
        assert!(start.answer.at_rest());
        let sunk = press.frame(LEAD_MS + press.response.press_ms() / 2.);
        assert!(
            (-sunk.answer.lift - motion::PRESS_DEPTH).abs() < 0.05,
            "{}",
            sunk.answer.lift
        );
        // The demonstration is the press itself: the lead, then the press, nothing after.
        assert_eq!(press.demo_ms(), LEAD_MS + press.response.press_ms());
        let after = press.frame(LEAD_MS + press.response.press_ms() + 1.);
        assert_eq!(after, press.rest());
        // With None the icon does not answer.
        let none = Scene::new(Anim::Focus(FocusAnimation::None), &tuning(1., 600.));
        assert!((0..30).all(|step| none.frame(step as f32 * 40.).answer.at_rest()));
    }

    #[test]
    fn a_closing_window_deflates_the_icon_and_it_comes_back() {
        let deflate = deflate();
        let bottom = deflate.frame(LEAD_MS + deflate.response.deflate_ms() / 2.);
        let look = bottom.answer;
        assert!(
            (look.scale - (1. - motion::SHRINK)).abs() < 0.02,
            "{}",
            look.scale
        );
        assert!(look.opacity < 0.6);
        assert_eq!(
            deflate.demo_ms(),
            LEAD_MS + deflate.response.deflate_ms(),
            "nothing is held after the deflate"
        );
        let after = deflate.frame(LEAD_MS + deflate.response.deflate_ms() + 1.);
        assert_eq!(after, deflate.rest());
        assert_eq!(deflate.frame(deflate.demo_ms() + 1.), deflate.rest());
        let none = Scene::new(Anim::Close(CloseAnimation::None), &tuning(1., 600.));
        assert!((0..40).all(|step| none.frame(step as f32 * 40.).answer.at_rest()));
    }

    #[test]
    fn an_unpinned_icon_vanishes_for_the_length_of_the_effect_then_comes_back() {
        let scene = unpin(UnpinAnimation::Burn);
        assert_eq!(scene.demo_ms(), LEAD_MS + 520. + HOLD_MS + TAIL_MS);
        let before = scene.frame(LEAD_MS - 1.);
        assert_eq!(before.present, 1.);
        assert!(before.pieces.is_empty(), "the icon is there, whole");
        // Once released the slot is empty and the pose draws what is left, up to the duration.
        let burning = scene.frame(LEAD_MS + 200.);
        assert_eq!(burning.present, 0.);
        assert!(!burning.pieces.is_empty());
        let over = scene.frame(LEAD_MS + 520. + 1.);
        assert_eq!(over.present, 0.);
        assert!(over.pieces.is_empty(), "nothing is left");
        // The slot stays empty while it is held, then the icon comes back.
        assert_eq!(scene.frame(scene.demo_ms() - TAIL_MS - 1.).present, 0.);
        let tail = scene.frame(scene.demo_ms() - TAIL_MS / 2.).present;
        assert!(tail > 0. && tail < 1.);
        assert_eq!(scene.frame(scene.demo_ms()), scene.rest());
        // A longer Effect takes longer; the particles and the spread are the Effect's.
        let mut slow = tuning(1., 1_200.);
        slow.particles = 12;
        let slow = Scene::new(Anim::Unpin(UnpinAnimation::Poof), &slow);
        assert!(slow.demo_ms() > scene.demo_ms());
        let puffs = |scene: &Scene| {
            scene
                .frame(LEAD_MS + 0.3 * scene.after_ms())
                .pieces
                .iter()
                .filter(|piece| matches!(piece, Piece::Dot { .. }))
                .count()
        };
        assert_eq!(puffs(&slow), 12 + 1);
        assert_eq!(puffs(&unpin(UnpinAnimation::Poof)), 7 + 1);
    }

    #[test]
    fn the_pieces_of_a_pose_are_those_of_the_dock() {
        let scene = unpin(UnpinAnimation::Shatter);
        let progress = 0.4;
        let drawn = scene.frame(LEAD_MS + progress * 520.).pieces;
        let expected = motion::unpin_pieces(
            UnpinAnimation::Shatter,
            progress,
            &motion::Vanishing {
                center: (16., 16.),
                size: 32.,
                particles: 7,
                spread: 30.,
            },
        );
        assert_eq!(drawn.len(), expected.len());
        for (a, b) in drawn.iter().zip(&expected) {
            // Same kind of piece, in the same order.
            assert_eq!(std::mem::discriminant(a), std::mem::discriminant(b));
        }
    }

    #[test]
    fn a_ring_keeps_to_the_room_it_has_in_the_dock() {
        // Half the gap to a neighbour is 10; the free space above the icon is 6: the room is 6.
        assert_eq!(ring_room(), 6.);
        for (preset, intensity) in [
            (LaunchAnimation::Ripple, 1.),
            (LaunchAnimation::Ripple, 2.),
            (LaunchAnimation::Orbit, 1.),
            (LaunchAnimation::Orbit, 2.),
        ] {
            let scene = launch(preset, intensity, 600.);
            assert_eq!(scene.response.room, 6.);
            for step in 0..200 {
                let frame = scene.frame(step as f32 * 20.);
                if let Some(ring) = frame.pose.ring {
                    assert!(
                        ring.outset <= ring_room() + 1e-3,
                        "{preset:?} {intensity}: {ring:?}"
                    );
                }
            }
        }
        // A Ripple at intensity 1 would spread by 8 px alone: here it stops at 6.
        let ripple = launch(LaunchAnimation::Ripple, 1., 600.);
        let widest = (0..200)
            .filter_map(|step| ripple.frame(step as f32 * 5.).pose.ring)
            .map(|ring| ring.outset)
            .fold(0., f32::max);
        assert!(widest > 5.5 && widest <= 6. + 1e-3, "{widest}");
    }

    #[test]
    fn the_halo_of_a_pulse_blurs_with_the_intensity_as_in_the_dock() {
        let blur = |intensity: f32| {
            let scene = launch(LaunchAnimation::Pulse, intensity, 600.);
            scene
                .frame(scene.response.cycle_ms(LaunchAnimation::Pulse) / 2.)
                .halo
        };
        assert!((blur(1.) - 15.).abs() < 1e-3);
        assert!((blur(2.) - 30.).abs() < 1e-3);
        assert!((blur(0.5) - 7.5).abs() < 1e-3);
    }

    #[test]
    fn the_previews_follow_the_intensity_and_the_duration_as_the_dock_does() {
        let hop = |scene: &Scene| {
            scene
                .frame(scene.response.cycle_ms(LaunchAnimation::Bounce) / 2.)
                .pose
                .lift
        };
        assert!((hop(&bounce(1., 600.)) - 10.).abs() < 0.01);
        assert!((hop(&bounce(2., 600.)) - 20.).abs() < 0.01);
        assert!((hop(&bounce(0.5, 600.)) - 5.).abs() < 0.01);
        // A slower Effect hops later and its demonstration is longer.
        assert!(bounce(1., 1_500.).frame(300.).pose.lift < bounce(1., 600.).frame(300.).pose.lift);
        assert!(bounce(1., 1_500.).demo_ms() > bounce(1., 600.).demo_ms());
        assert!(press(1_500.).demo_ms() > press(300.).demo_ms());
    }

    /// Every answer to a focus and to a closed window plays on the icon alone, from the click to its
    /// end, and the demonstration is that and nothing else.
    #[test]
    fn every_focus_and_close_animation_plays_its_pose_and_ends_at_rest() {
        for animation in FOCUSES.into_iter().filter(|a| *a != FocusAnimation::None) {
            let scene = Scene::new(Anim::Focus(animation), &tuning(1., 600.));
            let length = scene.response.focus_ms(animation);
            assert!(
                length > 0. && length <= motion::FOCUS_CAP_MS,
                "{animation:?}"
            );
            assert_eq!(scene.demo_ms(), LEAD_MS + length, "{animation:?}");
            let mid = scene.frame(LEAD_MS + length / 2.);
            assert!(!mid.answer.at_rest(), "{animation:?} moves");
            assert!(mid.pose.at_rest(), "no launch pose in a focus");
            assert_eq!(scene.frame(LEAD_MS + length + 1.), scene.rest());
            assert_eq!(scene.end(), scene.rest(), "reduced motion: nothing moves");
        }
        for animation in CLOSES.into_iter().filter(|a| *a != CloseAnimation::None) {
            let scene = Scene::new(Anim::Close(animation), &tuning(1., 600.));
            let length = scene.response.close_ms(animation);
            assert_eq!(scene.demo_ms(), LEAD_MS + length, "{animation:?}");
            let mid = scene.frame(LEAD_MS + length / 2.);
            assert!(!mid.answer.at_rest(), "{animation:?} moves");
            assert_eq!(scene.frame(LEAD_MS + length + 1.), scene.rest());
            assert_eq!(scene.end(), scene.rest());
        }
        // The new channels are drawn: a veil, a dissolve, a dot, a ring.
        let at = |anim, ms: f32| {
            let scene = Scene::new(anim, &tuning(1., 600.));
            scene.frame(LEAD_MS + ms).answer
        };
        assert!(at(Anim::Focus(FocusAnimation::LightUp), 100.).veil > 0.2);
        assert!(at(Anim::Focus(FocusAnimation::Ripple), 100.).ring.is_some());
        assert!(at(Anim::Focus(FocusAnimation::Pulse), 120.).grow > 2.9);
        assert!(at(Anim::Focus(FocusAnimation::Lift), 77.).lift > 3.9);
        assert!(at(Anim::Close(CloseAnimation::Dissolve), 210.).dissolved > 0.6);
        let dot = at(Anim::Close(CloseAnimation::ShrinkToDot), 209.);
        assert!(dot.collapse > 0.95 && dot.scale < 0.25, "{dot:?}");
        assert!(at(Anim::Close(CloseAnimation::Sink), 180.).lift < -6.);
        assert!(at(Anim::Close(CloseAnimation::Fade), 150.).opacity < 0.6);
    }

    /// Unpin and Ungroup take 520/600 of the common duration, and the intensity widens what flies
    /// off; set to none they only fade, which a card does not play.
    #[test]
    fn unpin_and_ungroup_follow_the_common_duration_and_intensity() {
        let scene = |intensity: f32, duration: f32| {
            Scene::new(
                Anim::Unpin(UnpinAnimation::Poof),
                &tuning(intensity, duration),
            )
        };
        assert_eq!(
            scene(1., 600.).demo_ms(),
            LEAD_MS + 520. + HOLD_MS + TAIL_MS
        );
        let slow = scene(1., 1_200.);
        assert!((slow.after_ms() - 1_040.).abs() < 1e-2);
        let reach = |scene: &Scene| {
            scene
                .pieces(0.6)
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Dot { x, y, .. } => Some(((x - 16.).powi(2) + (y - 16.).powi(2)).sqrt()),
                    _ => None,
                })
                .fold(0., f32::max)
        };
        assert!(reach(&scene(2., 600.)) > 1.5 * reach(&scene(1., 600.)));
        assert!(reach(&scene(0.5, 600.)) < reach(&scene(1., 600.)));
        for none in [
            Scene::new(Anim::Unpin(UnpinAnimation::None), &tuning(1., 600.)),
            Scene::new(Anim::Ungroup(UngroupAnimation::None), &tuning(1., 600.)),
        ] {
            assert_eq!(none.demo_ms(), 0., "{:?}", none.anim);
            assert_eq!(none.frame(500.), none.rest());
            assert_eq!(none.end(), none.rest(), "the icon stays: nothing is gone");
        }
        // The icon that is released leaves the top of a 92 px card free for what flies off it
        // (Burn's embers rise the highest), at the default spread and intensity.
        let above = loof_gpui_kit::preview_cards::TALL_PREVIEW_HEIGHT - BELOW - ICON;
        for preset in UNPINS.into_iter().filter(|p| *p != UnpinAnimation::None) {
            let scene = Scene::new(Anim::Unpin(preset), &tuning(1., 600.));
            for step in 0..=20 {
                for piece in scene.pieces(step as f32 / 20.) {
                    if let Piece::Dot { y, radius, .. } = piece {
                        assert!(y - radius >= -above, "{preset:?} at {step}: {y}");
                    }
                }
            }
        }
    }

    /// Every attention animation begins when the application asks, plays whole cycles of its period
    /// (at least two seconds) and ends at rest, where it began; None plays nothing.
    #[test]
    fn an_attention_demonstration_plays_whole_cycles_and_ends_at_rest() {
        for animation in ATTENTIONS
            .into_iter()
            .filter(|a| *a != AttentionAnimation::None)
        {
            for period in [200., 600., 1_100., 2_500., 5_000.] {
                let scene = attention(animation, period);
                let cycle = scene.attention_cycle_ms(animation);
                let play = scene.demo_ms() - LEAD_MS;
                assert!(
                    ((play / cycle).round() * cycle - play).abs() < 1e-2,
                    "{animation:?} {period}: {play} is not whole cycles of {cycle}"
                );
                assert!(
                    play >= ATTENTION_DEMO_MS.min(cycle),
                    "{animation:?} {period}"
                );
                // At rest before the application asks, and when the demonstration is over.
                assert_eq!(scene.frame(0.), scene.rest(), "{animation:?}");
                assert_eq!(
                    scene.frame(LEAD_MS - 1.),
                    scene.rest(),
                    "{animation:?}: nothing before the gesture"
                );
                assert_eq!(scene.frame(scene.demo_ms()), scene.rest(), "{animation:?}");
                // It loops: the same pose one cycle later.
                let at = LEAD_MS + 0.37 * cycle;
                if at + cycle < scene.demo_ms() {
                    let (here, next) = (scene.frame(at), scene.frame(at + cycle));
                    assert!(
                        (here.pose.glow - next.pose.glow).abs() < 1e-3
                            && (here.dot - next.dot).abs() < 1e-3
                            && (here.answer.lift - next.answer.lift).abs() < 1e-3
                            && (here.answer.slide - next.answer.slide).abs() < 1e-3,
                        "{animation:?} {period}"
                    );
                }
            }
        }
        // The default period: two cycles of 1.1 s.
        assert_eq!(
            attention(AttentionAnimation::Glow, 1_100.).demo_ms(),
            LEAD_MS + 2_200.
        );
        // None plays nothing, and its card is a fixed preview.
        let none = attention(AttentionAnimation::None, 1_100.);
        assert_eq!(none.demo_ms(), 0.);
        assert_eq!(none.frame(500.), none.rest());
        assert_eq!(none.end(), none.rest());
    }

    /// Each attention animation draws its own pose on the icon alone: a halo, a swell, a hop, a ring, a
    /// shake, a veil or a dot, at the colour, the period and the radius set.
    #[test]
    fn each_attention_animation_draws_its_pose_on_the_icon_alone() {
        let scene = |animation| attention(animation, 1_100.);
        let mid = |animation: AttentionAnimation, ms: f32| scene(animation).frame(LEAD_MS + ms);
        // Glow: the halo of the former attention Effect, at the radius set, nothing else moves.
        let glow = mid(AttentionAnimation::Glow, 550.);
        assert!((glow.pose.glow - 1.).abs() < 1e-3 && glow.halo == 13.);
        assert!(glow.answer.at_rest() && glow.dot == 0.);
        // Pulse: swells by 4 px, with no halo.
        let pulse = mid(AttentionAnimation::Pulse, 550.);
        assert!((pulse.answer.grow - 4.).abs() < 1e-3);
        assert!(pulse.pose.glow == 0. && pulse.halo == 0.);
        // Bounce: a unit high at the top of the first hop.
        let hop = mid(
            AttentionAnimation::Bounce,
            motion::ATTENTION_BOUNCE_FIRST / 2. * motion::ATTENTION_BOUNCE_MS,
        );
        assert!((hop.answer.lift - 10.).abs() < 1e-3, "{hop:?}");
        // Ring: a ring around the icon, in the room it has in the Dock.
        let ring = mid(AttentionAnimation::Ring, 300.).answer.ring.unwrap();
        assert!(ring.outset <= ring_room() + 1e-3 && ring.closed());
        // Wiggle: the icon is moved along the Dock, the preview draws it shifted.
        let shaken = (0..42)
            .map(|step| {
                mid(AttentionAnimation::Wiggle, step as f32 * 10.)
                    .answer
                    .slide
            })
            .fold(0., |widest: f32, slide| widest.max(slide.abs()));
        assert!(shaken > 1.5, "{shaken}");
        // Breathe: a veil, nothing else.
        let veil = mid(AttentionAnimation::Breathe, 550.);
        assert!(veil.answer.veil > 0.2 && veil.pose.glow == 0. && veil.dot == 0.);
        // Dot: a dot on a corner, blinking.
        let dot = mid(AttentionAnimation::Dot, 550.);
        assert!(dot.dot > 0.95 && dot.answer.at_rest() && dot.pose.glow == 0.);
        assert!(mid(AttentionAnimation::Dot, 0.).dot < 0.35);
        // The period of the page is the period of the preview: twice as long, twice as slow.
        let slow = attention(AttentionAnimation::Glow, 3_000.);
        assert!((slow.frame(LEAD_MS + 1_500.).pose.glow - 1.).abs() < 1e-3);
        assert!(slow.demo_ms() > scene(AttentionAnimation::Glow).demo_ms());
        // The intensity scales what moves, not the halo or the dot.
        let strong = Scene::new(
            Anim::Attention(AttentionAnimation::Bounce),
            &tuning(2., 600.),
        );
        assert!(
            (strong
                .frame(LEAD_MS + motion::ATTENTION_BOUNCE_FIRST / 2. * motion::ATTENTION_BOUNCE_MS)
                .answer
                .lift
                - 20.)
                .abs()
                < 1e-3
        );
    }

    /// Attention is never shown by nothing: with Windows animations off the card shows the steady mark
    /// the Dock draws (a steady halo, a steady dot for the Badge dot), and it does not move.
    #[test]
    fn with_motion_reduced_attention_is_a_steady_mark() {
        for animation in ATTENTIONS
            .into_iter()
            .filter(|a| *a != AttentionAnimation::None)
        {
            let end = attention(animation, 1_100.).end();
            assert_ne!(end, Frame::default(), "{animation:?} is told by something");
            assert!(end.answer.at_rest(), "{animation:?}: nothing moves");
            assert!(end.pieces.is_empty() && end.present == 1.);
            if animation == AttentionAnimation::Dot {
                assert_eq!((end.dot, end.pose.glow), (1., 0.), "a steady dot");
            } else {
                assert_eq!(
                    (end.dot, end.pose.glow, end.halo),
                    (0., motion::ATTENTION_STILL_GLOW, 13.),
                    "{animation:?}: a steady halo"
                );
            }
        }
        // None stays silent.
        assert_eq!(
            attention(AttentionAnimation::None, 1_100.).end(),
            Frame::default()
        );
    }

    #[test]
    fn the_frame_of_a_card_holds_the_highest_hop_and_the_largest_pulse() {
        // The icon sits `BELOW` px above the bottom of the field: the free height above it holds
        // the highest hop (intensity 2) and the largest swell.
        let inner = loof_gpui_kit::preview_cards::PREVIEW_HEIGHT;
        let above = inner - BELOW - ICON;
        let highest = 2. * motion::LAUNCH_UNIT;
        assert!(
            above >= highest,
            "{above} px above the icon, a hop of {highest}"
        );
    }
}
