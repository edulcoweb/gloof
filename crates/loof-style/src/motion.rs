//! The motion of the Dock's Dock app response Effect (`gloof-dock-app-response`), as pure functions
//! of time: no clock, no window, no GPUI. The GPUI host draws what they
//! return on the real Dock; the Settings page can draw the very same curves on its previews.
//!
//! # Using it
//!
//! Build a [`Response`] from the Effect's two common parameters (`intensity`, `duration`), then ask
//! it for the pose of an icon `elapsed_ms` after the gesture began. Every time is wall-clock
//! milliseconds since the gesture began, never a phase.
//!
//! ```
//! use loof_style::LaunchAnimation;
//! use loof_style::motion::Response;
//!
//! let effect = Response::new(1., 600.);
//! // A launch: `ended_ms` is when its last cycle ends (the window appeared at 150 ms: the launch
//! // plays two cycles at least, so [`Response::launch_end_ms`] says 1 200 ms), `None` while the
//! // launch still waits. `None` back: the animation is over, nothing is drawn.
//! let ended = effect.launch_end_ms(LaunchAnimation::Bounce, 150.);
//! assert_eq!(ended, 1_200.);
//! let waiting = effect.launch_frame(LaunchAnimation::Bounce, 150., Some(ended)).unwrap();
//! assert!(waiting.lift > 0., "the window is there, the hop goes on");
//! let landing = effect.launch_frame(LaunchAnimation::Rise, 1_300., Some(1_200.)).unwrap();
//! assert!(landing.lift > 0., "a Rise settles from its height");
//! assert!(effect.launch_frame(LaunchAnimation::Bounce, 1_400., Some(ended)).is_none());
//! // A click on an open application sinks the icon, a closed window deflates it.
//! assert!(effect.press(75.) > 0.);
//! assert!(effect.deflate(180., true).scale < 1.);
//! ```
//!
//! - **Launch** ([`Response::launch`], [`Response::launch_frame`]): the pose is a [`LaunchPose`], in
//!   logical pixels against the place of the icon at rest. `lift` runs away from the screen edge;
//!   `grow` is added to the side of the icon; `glow` is the opacity of its halo; [`Ring`] is a
//!   stroke drawn around the icon. The presets: Bounce, Pulse, Rise, Ripple, Orbit and None.
//! - **Landing**: a launch does not stop when the window appears (or at the timeout): the icon
//!   finishes the cycle under way, and plays [`MIN_LAUNCH_CYCLES`] of them at least
//!   ([`Response::launch_end_ms`]; for a Rise the cycles count after its rise). Only then does it
//!   settle toward rest in [`LAND_MS`], from the pose it has at the end of that cycle
//!   ([`Response::settle`]), so that nothing stops with a jump: a Rise and an Orbit do not end a
//!   cycle at rest, the others do.
//! - **Focus** ([`Response::focus`], [`Response::focus_ms`]) answers an application taking the focus,
//!   whatever the origin (a click on its icon among them), with a [`Pose`]: Press (the icon sinks
//!   toward the screen edge and comes back), Pulse (one short swell, no halo), Light up (a white
//!   veil), Lift (a tap up) or Ripple (one ring). None is over within [`FOCUS_CAP_MS`].
//! - **Close** ([`Response::close`], [`Response::leave_pose`], [`Response::room_left_of`]) answers a
//!   window that closes: Deflate (the icon shrinks and fades), Fade, Sink, Dissolve or Shrink to
//!   dot, then it comes back or, when the application leaves the Dock, goes on to nothing on a leg
//!   of its own while its neighbours close up. A window among several plays it at half strength.
//! - **Unpin and Ungroup** ([`Response::unpin_ms`], [`unpin_pieces`], [`ungroup_pieces`]) answer an
//!   icon or a group that leaves the Dock, with the pieces of their own poses.
//!
//! - **Attention** ([`Response::attention`], [`Response::attention_beat`], [`attention_still`])
//!   tells that an application asks for attention (a flashing taskbar button), for as long as it
//!   does, with an [`AttentionPose`]: Glow (the halo that was the Effect `gloof-dock-attention`),
//!   Pulse, Bounce, Ring, Wiggle, Breathe or Dot. The cadence is calm: a beat per period, an
//!   animation that moves (a hop, a shake, a ring) is over well before the next one and the icon
//!   rests in between, which is when nothing needs to be drawn ([`AttentionBeat`]). With Windows
//!   animations off a steady mark tells it instead ([`AttentionAnimation::drawn`]).
//!
//! A pose that two situations share has one name and one function, with the constants of the
//! situation: Pulse and Ripple are the launch's, the focus's and the attention's ([`pulse_grow`],
//! [`ripple_ring`]), Fade is the close's, the unpin's and the ungroup's ([`fade_out`]), Zap the
//! unpin's and the ungroup's.
//!
//! # Scales
//!
//! `intensity` multiplies every travel and size. `duration` (milliseconds) is the reference cycle:
//! it is the length of one Bounce hop or Pulse swell and the base of every other duration, through
//! the tempo ([`tempo`]: `duration` over [`REFERENCE_MS`]). A Press lasts [`PRESS_MS`] and a
//! Deflate [`DEFLATE_MS`] at the reference duration (every other answer to a focus or a closed window
//! has its own fraction of it, see [`focus_ms`] and [`close_ms`]), an Unpin or an Ungroup
//! [`UNPIN_MS`], and Rise, Ripple and Orbit repeat every [`RISE_CYCLE_MS`], [`RIPPLE_CYCLE_MS`] and
//! [`ORBIT_CYCLE_MS`] of it, all multiplied by the tempo. The pure functions that take `elapsed_ms`
//! without a [`Response`] ([`deflate_at`], [`leave_at`], [`room_at`], [`focus_pose_at`],
//! [`close_pose_at`], [`parabola`]) count reference milliseconds: divide the wall-clock time by the
//! tempo.
//!
//! # Drawing the ring
//!
//! A [`Ring`] is described around a rounded square (the icon): [`Ring::outset`] is the distance
//! from its outline to the outer edge of the stroke, which is [`Ring::thickness`] wide, inward. A
//! closed ring (`sweep` of 360) is a single rounded outline, whose corner radius is that of the icon
//! plus the outset. An arc is drawn as a chain of round marks along the outline ([`arc_marks`]),
//! which hold a constant speed along it, keep their full opacity over the first half of the arc
//! behind the head and fade over the second half. [`ring_stroke`] gives the geometry of either, for
//! whoever draws it (the Dock, the previews of Settings), and [`ring_room`] the room a ring has in a
//! Dock.
//!
//! # What an icon leaves when it is unpinned
//!
//! [`unpin_pieces`] and [`ungroup_pieces`] are the poses of the Unpin and Ungroup situations (the
//! former Effect gloof-dock-unpin, merged into Dock app response): a list of
//! [`Piece`]s (dots, bars, a ring, a frame, the pictures of the icon or of a group's cells) at a
//! progress from 0 to 1, in the coordinates of the window that draws them. The Dock maps each piece
//! to an element over its real icons; the previews of Settings map them to a small neutral icon.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::easing::CubicBezier;
use crate::{
    AttentionAnimation, CloseAnimation, FocusAnimation, LaunchAnimation, Rgba, UngroupAnimation,
    UnpinAnimation,
};

/// The duration of the Effect at which the reference times below are the times of the Effect, in
/// milliseconds.
pub const REFERENCE_MS: f32 = 600.;

/// The tempo of an Effect whose `duration` is `duration_ms`: 1 at [`REFERENCE_MS`], 2 for twice as
/// long. Nothing runs backwards or stands still.
pub fn tempo(duration_ms: f32) -> f32 {
    (duration_ms / REFERENCE_MS).max(0.05)
}

/// How many cycles a launch plays at least once it is answered, whatever the animation, however
/// early the window shows (a Rise counts them after its rise). A launch that waits for nothing (a
/// file, an icon that arrives with its window) plays one.
pub const MIN_LAUNCH_CYCLES: u32 = 2;

/// The travel at intensity 1 that every launch pose is a fraction of, in logical pixels: a Bounce
/// hops by it, a Pulse swells by it.
pub const LAUNCH_UNIT: f32 = 10.;
/// The blur radius of the halo of a Pulse, in [`LAUNCH_UNIT`]s (times the intensity).
pub const HALO_BLUR: f32 = 1.5;
/// How long the icon takes to settle to rest when its launch ends, in milliseconds (ease-out
/// cubic). Not scaled by the tempo: a settle is a reaction, not a cycle.
pub const LAND_MS: f32 = 120.;

/// Rise: the period of its breath once risen, in milliseconds at the reference tempo.
pub const RISE_CYCLE_MS: f32 = 1_200.;
/// Rise: the rise takes this share of a cycle (ease-out cubic).
pub const RISE_SHARE: f32 = 0.25;
/// Rise: how high it rises, in [`LAUNCH_UNIT`]s.
pub const RISE_HEIGHT: f32 = 0.5;
/// Rise: how far the breath goes beyond the risen height, in [`LAUNCH_UNIT`]s.
pub const RISE_BREATH: f32 = 0.2;

/// Ripple: the period of a ring, in milliseconds at the reference tempo.
pub const RIPPLE_CYCLE_MS: f32 = 1_100.;
/// Ripple: how far a ring spreads, in [`LAUNCH_UNIT`]s.
pub const RIPPLE_SPREAD: f32 = 0.8;
/// Ripple: the opacity of a ring as it leaves the icon.
pub const RIPPLE_OPACITY: f32 = 0.7;
/// The farthest a ring ever goes from the icon, in logical pixels: the half of a 20 px gap between
/// icons. The Dock lowers it to the room it really has ([`Response::within`]).
pub const RING_REACH: f32 = 9.;
/// The stroke of a ring, in logical pixels (a Ripple thickens a little as it spreads).
pub const RING_THICKNESS: f32 = 1.5;
/// The stroke of the arc of an Orbit, in logical pixels: a little thicker than a Ripple's ring, as
/// it is the whole gesture and not a wave that passes.
pub const ORBIT_THICKNESS: f32 = 2.;
/// The side of the icon the thickening of a Ripple is measured against, in logical pixels.
const RING_ICON: f32 = 32.;

/// Orbit: the period of a turn, in milliseconds at the reference tempo.
pub const ORBIT_CYCLE_MS: f32 = 1_200.;
/// Orbit: the length of the arc at intensity 1, in degrees of the outline (a quarter of it).
pub const ORBIT_ARC: f32 = 90.;
/// Orbit: the shortest and the longest arc, in degrees.
pub const ORBIT_ARC_RANGE: (f32, f32) = (45., 180.);
/// Orbit: the opacity of the head of the arc.
pub const ORBIT_OPACITY: f32 = 0.9;
/// Orbit: the arc fades in over this long when the launch begins, in milliseconds.
pub const ORBIT_FADE_IN_MS: f32 = 120.;

/// How long a Press lasts, in milliseconds at the reference tempo (a quarter of it).
pub const PRESS_MS: f32 = 150.;
/// How far a Press sinks toward the screen edge at intensity 1, in logical pixels.
pub const PRESS_DEPTH: f32 = 3.;

/// How long the icon deflates, in milliseconds: down, then back (three fifths of the reference).
pub const DEFLATE_MS: f32 = 360.;
/// How long each leg of a Deflate lasts, in milliseconds.
pub const DEFLATE_LEG_MS: f32 = DEFLATE_MS / 2.;
/// How much of its size an icon loses at the bottom of a Deflate at intensity 1.
pub const SHRINK: f32 = 0.16;
/// How much opacity an icon loses for each unit of size it loses: 16 % of size, 48 % of opacity.
pub const FADE_PER_SHRINK: f32 = 3.;
/// The share of a Deflate played when the window closed is not the last one of its application.
pub const ONE_OF_MANY: f32 = 0.5;

/// How long an Unpin or an Ungroup lasts, in milliseconds at the reference tempo: 520 ms at the
/// default duration, which is what the Effect `gloof-dock-unpin` always played.
pub const UNPIN_MS: f32 = 520.;

/// An icon that leaves the Dock starts closing the gap this long before it has gone, in
/// milliseconds.
pub const CLOSE_UP_AFTER_MS: f32 = DEFLATE_LEG_MS - 20.;
/// How long the neighbours of an icon that left take to close up, in milliseconds.
pub const CLOSE_UP_MS: f32 = 220.;
/// How long an icon that leaves the Dock stays in its layout, in milliseconds.
pub const LEAVE_MS: f32 = CLOSE_UP_AFTER_MS + CLOSE_UP_MS;

/// A stroke drawn around the icon: the ring of a Ripple, the arc of an Orbit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    /// Distance from the outline of the icon to the outer edge of the stroke, in logical pixels.
    pub outset: f32,
    /// Width of the stroke, drawn inward from the outer edge, in logical pixels.
    pub thickness: f32,
    /// Opacity, in [0, 1], of the whole ring or of the head of the arc.
    pub opacity: f32,
    /// Where the head of the arc is, in degrees of the outline clockwise from the middle of its
    /// top edge, in [0, 360). Meaningless for a closed ring.
    pub head: f32,
    /// How much of the outline the arc covers behind its head, in degrees of it (90 is a quarter of
    /// its length, not of the angle seen from the centre): 360 or more is a closed ring. An arc
    /// keeps its opacity over the first half behind its head and fades over the second.
    pub sweep: f32,
}

impl Ring {
    /// Is it a whole outline rather than an arc?
    pub fn closed(&self) -> bool {
        self.sweep >= 360.
    }
}

/// How a launching icon is drawn, against its place at rest.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LaunchPose {
    /// Distance from the screen edge, in logical pixels.
    pub lift: f32,
    /// Pixels added to the side of the icon.
    pub grow: f32,
    /// Opacity of the halo, in [0, 1].
    pub glow: f32,
    /// A stroke around the icon, if the preset draws one.
    pub ring: Option<Ring>,
}

impl LaunchPose {
    /// Is the icon at rest, with nothing around it?
    pub fn at_rest(&self) -> bool {
        *self == Self::default()
    }
}

/// The two parameters that every answer of the Effect shares, and the room the icon has around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Response {
    /// Multiplier of every travel and size.
    pub intensity: f32,
    /// The reference cycle, in milliseconds (see [`tempo`]).
    pub duration_ms: f32,
    /// How far a stroke may go from the icon, in logical pixels, at most [`RING_REACH`].
    pub room: f32,
}

impl Response {
    /// An Effect with this `intensity` and this `duration`, in the room of [`RING_REACH`].
    pub const fn new(intensity: f32, duration_ms: f32) -> Self {
        Self {
            intensity,
            duration_ms,
            room: RING_REACH,
        }
    }

    /// The same Effect in `room` pixels around the icon (clamped to [0, [`RING_REACH`]]): the Dock
    /// gives the half of the free space between two icons, or between an icon and the edge of its
    /// capsule, so that a ring never leaves the Dock or reaches a neighbour.
    pub fn within(self, room: f32) -> Self {
        Self {
            room: room.clamp(0., RING_REACH),
            ..self
        }
    }

    /// See [`tempo`].
    pub fn tempo(&self) -> f32 {
        tempo(self.duration_ms)
    }

    /// The travel every launch pose is a fraction of: [`LAUNCH_UNIT`] times the intensity.
    pub fn unit(&self) -> f32 {
        LAUNCH_UNIT * self.intensity.max(0.)
    }

    /// The blur radius of the halo of a Pulse, in logical pixels: [`HALO_BLUR`] units, so that the
    /// halo spreads as far as the icon swells.
    pub fn halo_blur(&self) -> f32 {
        HALO_BLUR * self.unit()
    }

    /// The period of what `preset` repeats while it waits, in milliseconds: a Bounce hop, a Pulse
    /// swell, a Rise breath, a Ripple ring, an Orbit turn.
    pub fn cycle_ms(&self, preset: LaunchAnimation) -> f32 {
        let reference = match preset {
            LaunchAnimation::Bounce | LaunchAnimation::Pulse | LaunchAnimation::None => {
                REFERENCE_MS
            }
            LaunchAnimation::Rise => RISE_CYCLE_MS,
            LaunchAnimation::Ripple => RIPPLE_CYCLE_MS,
            LaunchAnimation::Orbit => ORBIT_CYCLE_MS,
        };
        reference * self.tempo()
    }

    /// How long `preset` plays when nothing tells when to stop (a launch with no window to wait
    /// for, like a file opened in another application): one cycle, and for a Rise its rise first.
    /// Zero for None.
    pub fn one_shot_ms(&self, preset: LaunchAnimation) -> f32 {
        match preset {
            LaunchAnimation::None => 0.,
            LaunchAnimation::Rise => self.rise_ms() + self.cycle_ms(preset),
            _ => self.cycle_ms(preset),
        }
    }

    /// When a launch that was answered `answered_ms` after it began ends, in milliseconds after it
    /// began: a launch is never cut short by its window. The cycle under way is finished, and
    /// [`MIN_LAUNCH_CYCLES`] are played at least; a Rise counts its cycles after its rise
    /// ([`Response::rise_ms`]). `answered_ms` is when the window appeared or, when none did, the
    /// timeout. After it the icon settles over [`LAND_MS`] (see [`Response::launch_frame`]). None
    /// plays nothing and ends when it is answered.
    pub fn launch_end_ms(&self, preset: LaunchAnimation, answered_ms: f32) -> f32 {
        let answered = answered_ms.max(0.);
        if preset == LaunchAnimation::None {
            return answered;
        }
        let lead = match preset {
            LaunchAnimation::Rise => self.rise_ms(),
            _ => 0.,
        };
        let cycle = self.cycle_ms(preset).max(1.);
        // A cycle that ends within a thousandth of itself of the answer has ended with it.
        let under_way = ((answered - lead) / cycle - 1e-3).ceil().max(0.);
        lead + under_way.max(MIN_LAUNCH_CYCLES as f32) * cycle
    }

    /// How long the icon of a Rise takes to rise, in milliseconds.
    pub fn rise_ms(&self) -> f32 {
        RISE_SHARE * self.cycle_ms(LaunchAnimation::Rise)
    }

    /// The pose of `preset` `elapsed_ms` after the launch began, while it waits. A pure function of
    /// time; the cyclic ones start and end each cycle at rest, a Rise rises once and then breathes.
    ///
    /// - Bounce: a hop of one unit, rising fast then slowing, falling back faster (a parabola).
    /// - Pulse: the icon swells by one unit and comes back, with a halo that follows it (a sine).
    /// - Rise: the icon rises by half a unit (ease-out cubic, a quarter of a cycle), then breathes
    ///   by a fifth of a unit about that height (a sine) as long as the launch waits.
    /// - Ripple: a ring leaves the outline of the icon, spreads by 0.8 unit (ease-out cubic) at most
    ///   [`Response::room`] and fades (quadratically), once per cycle; the icon does not move.
    /// - Orbit: an arc of 90 degrees of the outline times the intensity (45 to 180), [`ORBIT_THICKNESS`]
    ///   thick, turns around the icon at a constant speed, one turn per cycle, fading in over
    ///   [`ORBIT_FADE_IN_MS`].
    /// - None: the icon stays at rest.
    pub fn launch(&self, preset: LaunchAnimation, elapsed_ms: f32) -> LaunchPose {
        let t = elapsed_ms.max(0.);
        let unit = self.unit();
        let cycle = self.cycle_ms(preset).max(1.);
        let phase = (t / cycle).fract();
        match preset {
            LaunchAnimation::None => LaunchPose::default(),
            LaunchAnimation::Bounce => LaunchPose {
                lift: unit * parabola(phase),
                ..LaunchPose::default()
            },
            LaunchAnimation::Pulse => LaunchPose {
                grow: pulse_grow(unit, 1., phase),
                glow: swell(phase),
                ..LaunchPose::default()
            },
            LaunchAnimation::Rise => {
                let rise = self.rise_ms().max(1.);
                let risen = RISE_HEIGHT * unit;
                let lift = if t < rise {
                    risen * ease_out(t / rise)
                } else {
                    risen + RISE_BREATH * unit * swell(((t - rise) / cycle).fract())
                };
                LaunchPose {
                    lift,
                    ..LaunchPose::default()
                }
            }
            LaunchAnimation::Ripple => LaunchPose {
                ring: ripple_ring(RIPPLE_SPREAD * unit, self.room, phase),
                ..LaunchPose::default()
            },
            LaunchAnimation::Orbit => {
                // The stroke hugs the outline: as thick as it is far, at most the room it has.
                let thickness = ORBIT_THICKNESS.min(self.room.clamp(0., RING_REACH));
                let fade = CubicBezier::EASE_OUT.ease(t / ORBIT_FADE_IN_MS);
                LaunchPose {
                    ring: (thickness > 0.).then(|| Ring {
                        outset: thickness,
                        thickness,
                        opacity: ORBIT_OPACITY * fade,
                        head: 360. * phase,
                        sweep: (ORBIT_ARC * self.intensity.max(0.))
                            .clamp(ORBIT_ARC_RANGE.0, ORBIT_ARC_RANGE.1),
                    }),
                    ..LaunchPose::default()
                }
            }
        }
    }

    /// The pose `since_ms` after a launch ended with the icon in pose `from`: every channel eases
    /// out to rest over [`LAND_MS`] (cubic), the stroke of a ring where it was, fading. Rest from
    /// then on.
    pub fn settle(&self, from: LaunchPose, since_ms: f32) -> LaunchPose {
        let left = 1. - ease_out(since_ms.max(0.) / LAND_MS);
        LaunchPose {
            lift: from.lift * left,
            grow: from.grow * left,
            glow: from.glow * left,
            ring: from.ring.map(|ring| Ring {
                opacity: ring.opacity * left,
                ..ring
            }),
        }
    }

    /// What is drawn `elapsed_ms` after a launch began, given when it ended (`ended_ms` after it
    /// began, as [`Response::launch_end_ms`] tells; `None` while it waits). Up to the end the pose
    /// of [`Response::launch`], then the icon settles from the pose it had then; `None` once it is
    /// back at rest, and for the preset None, which draws nothing.
    pub fn launch_frame(
        &self,
        preset: LaunchAnimation,
        elapsed_ms: f32,
        ended_ms: Option<f32>,
    ) -> Option<LaunchPose> {
        if preset == LaunchAnimation::None {
            return None;
        }
        let elapsed = elapsed_ms.max(0.);
        let Some(end) = ended_ms
            .map(|end| end.max(0.))
            .filter(|end| elapsed >= *end)
        else {
            return Some(self.launch(preset, elapsed));
        };
        let since = elapsed - end;
        // A cycle that ends at `end` ends in its last instant, not in the first of the next one. The
        // other presets come back to the same pose, but the ring of a Ripple is out and gone at the
        // end of a cycle, where it is new at the start of the next.
        let cycle = self.cycle_ms(preset).max(1.);
        let last = if preset == LaunchAnimation::Ripple && end > 0. && (end / cycle).fract() < 1e-3
        {
            end - 1e-3 * cycle
        } else {
            end
        };
        (since < LAND_MS).then(|| self.settle(self.launch(preset, last), since))
    }

    /// When a launch that ended `ended_ms` after it began is over, in milliseconds after it began.
    pub fn launch_over_ms(ended_ms: f32) -> f32 {
        ended_ms.max(0.) + LAND_MS
    }

    /// How long a Press lasts, in milliseconds.
    pub fn press_ms(&self) -> f32 {
        PRESS_MS * self.tempo()
    }

    /// How far a Press has sunk the icon toward the screen edge `elapsed_ms` after the click, in
    /// logical pixels (see [`press_depth`]).
    pub fn press(&self, elapsed_ms: f32) -> f32 {
        press_depth(self.intensity) * parabola(elapsed_ms / self.press_ms())
    }

    /// How long a Deflate lasts, in milliseconds.
    pub fn deflate_ms(&self) -> f32 {
        DEFLATE_MS * self.tempo()
    }

    /// How a Deflate draws the icon that stays `elapsed_ms` after the window closed: `last` is the
    /// last window of its application (the whole Deflate), otherwise [`ONE_OF_MANY`] of it.
    pub fn deflate(&self, elapsed_ms: f32, last: bool) -> Look {
        deflate_at(elapsed_ms / self.tempo(), strength(self.intensity, last))
    }

    /// How the icon of an application that left the Dock is drawn `elapsed_ms` after its last
    /// window closed.
    pub fn leave(&self, elapsed_ms: f32) -> Look {
        leave_at(elapsed_ms / self.tempo(), self.intensity)
    }

    /// What remains of the room that icon takes in the layout `elapsed_ms` after its last window
    /// closed, from 1 to 0.
    pub fn room_left(&self, elapsed_ms: f32) -> f32 {
        room_at(elapsed_ms / self.tempo())
    }

    /// How long an icon that leaves the Dock stays in its layout, in milliseconds.
    pub fn leave_ms(&self) -> f32 {
        LEAVE_MS * self.tempo()
    }

    /// How long the answer of `animation` to a focus lasts, in milliseconds (see [`focus_ms`]).
    pub fn focus_ms(&self, animation: FocusAnimation) -> f32 {
        focus_ms(animation) * self.tempo()
    }

    /// How the icon answers a focus `elapsed_ms` after it was taken (see [`focus_pose_at`]); a ring
    /// goes as far as [`Response::room`].
    pub fn focus(&self, animation: FocusAnimation, elapsed_ms: f32) -> Pose {
        focus_pose_at(
            animation,
            elapsed_ms / self.tempo(),
            self.intensity,
            self.room,
        )
    }

    /// How long the icon that stays answers a closed window with `animation`, in milliseconds.
    pub fn close_ms(&self, animation: CloseAnimation) -> f32 {
        close_ms(animation) * self.tempo()
    }

    /// How the icon that stays answers a closed window `elapsed_ms` after it closed: `last` is the
    /// last window of its application (the whole answer), otherwise [`ONE_OF_MANY`] of it (see
    /// [`close_pose_at`]).
    pub fn close(&self, animation: CloseAnimation, elapsed_ms: f32, last: bool) -> Pose {
        close_pose_at(
            animation,
            elapsed_ms / self.tempo(),
            strength(self.intensity, last),
        )
    }

    /// How the icon of an application that left the Dock is drawn `elapsed_ms` after its last window
    /// closed (see [`leave_pose_at`]).
    pub fn leave_pose(&self, animation: CloseAnimation, elapsed_ms: f32) -> Pose {
        leave_pose_at(animation, elapsed_ms / self.tempo(), self.intensity)
    }

    /// How long the icon that leaves stays in its layout with `animation`, in milliseconds.
    pub fn leave_ms_of(&self, animation: CloseAnimation) -> f32 {
        leave_total_ms(animation) * self.tempo()
    }

    /// What remains of the room that icon takes in the layout `elapsed_ms` after its last window
    /// closed, from 1 to 0 (see [`room_after`]).
    pub fn room_left_of(&self, animation: CloseAnimation, elapsed_ms: f32) -> f32 {
        room_after(animation, elapsed_ms / self.tempo())
    }

    /// How long an Unpin or an Ungroup lasts, in milliseconds: [`UNPIN_MS`] of the reference, so
    /// 520 ms at the default duration.
    pub fn unpin_ms(&self) -> f32 {
        UNPIN_MS * self.tempo()
    }

    /// Where and how large the icon or the group that leaves is, with the Effect's own tuning: the
    /// intensity multiplies how far the particles travel (`spread` is the parameter of the Effect).
    pub fn vanishing(
        &self,
        center: (f32, f32),
        size: f32,
        particles: u32,
        spread: f32,
    ) -> Vanishing {
        Vanishing {
            center,
            size,
            particles,
            spread: spread * self.intensity.max(0.),
        }
    }
}

/// How an icon is drawn against its place at rest: its size, and its opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub scale: f32,
    pub opacity: f32,
}

impl Look {
    pub const REST: Self = Self {
        scale: 1.,
        opacity: 1.,
    };
}

/// The parabola `4p(1−p)`: from rest to 1 halfway and back to rest, symmetric. A Bounce lifts by it,
/// a Press sinks by it.
pub fn parabola(progress: f32) -> f32 {
    let p = progress.clamp(0., 1.);
    4. * p * (1. - p)
}

/// The sine swell `½ − ½·cos 2πp`: from rest to 1 halfway and back, smooth at both ends. A Pulse
/// and the breath of a Rise follow it.
pub fn swell(progress: f32) -> f32 {
    0.5 - 0.5 * (progress * TAU).cos()
}

/// Cubic ease-out `1−(1−t)³` of a progress from 0 to 1.
pub fn ease_out(progress: f32) -> f32 {
    1. - (1. - progress.clamp(0., 1.)).powi(3)
}

/// CSS `ease-in`, the curve of the `leave` state of the Dock.
fn ease_in(progress: f32) -> f32 {
    CubicBezier(0.42, 0., 1., 1.).ease(progress)
}

/// How far a Press sinks, in logical pixels: [`PRESS_DEPTH`] scaled by the `intensity`. The
/// open-window indicator stays where it is and is drawn over the icon, like the window counter and
/// the focus indicator: with its default dot, which touches the icon, a depth bounded by the free
/// band between the two was always nil and the Press never played.
pub fn press_depth(intensity: f32) -> f32 {
    PRESS_DEPTH * intensity.max(0.)
}

/// The icon that stays, `elapsed_ms` (reference time) into a Deflate of the given `strength` (the
/// intensity of the Effect, times [`ONE_OF_MANY`] for a window among several): it shrinks by
/// `16 % × strength` and fades by three times as much in the first leg (ease-in), then comes back
/// in the second (cubic ease-out). Opacity never goes below nothing.
pub fn deflate_at(elapsed_ms: f32, strength: f32) -> Look {
    let shrink = (SHRINK * strength.max(0.)).min(1. / FADE_PER_SHRINK);
    let t = elapsed_ms.max(0.);
    let depth = if t < DEFLATE_LEG_MS {
        ease_in(t / DEFLATE_LEG_MS)
    } else {
        1. - ease_out((t - DEFLATE_LEG_MS) / DEFLATE_LEG_MS)
    };
    Look {
        scale: 1. - shrink * depth,
        opacity: 1. - FADE_PER_SHRINK * shrink * depth,
    }
}

/// The icon that leaves the Dock, `elapsed_ms` (reference time) into its Deflate: the first leg
/// goes on to nothing instead of coming back (size twice the shrink of the Deflate, opacity zero).
pub fn leave_at(elapsed_ms: f32, intensity: f32) -> Look {
    let shrink = (SHRINK * intensity.max(0.)).min(0.45);
    let ease = ease_in(elapsed_ms.max(0.) / DEFLATE_LEG_MS);
    Look {
        scale: 1. - 2. * shrink * ease,
        opacity: 1. - ease,
    }
}

/// What remains of the room an icon that left the Dock takes in its layout, from 1 to 0: its
/// neighbours close up in [`CLOSE_UP_MS`] (cubic ease-out), [`CLOSE_UP_AFTER_MS`] after it began to
/// leave. Reference time.
pub fn room_at(elapsed_ms: f32) -> f32 {
    1. - ease_out((elapsed_ms - CLOSE_UP_AFTER_MS) / CLOSE_UP_MS)
}

/// The strength of the Deflate of an icon that stays: the whole intensity for the last window of an
/// application, [`ONE_OF_MANY`] of it for one among several.
pub fn strength(intensity: f32, last: bool) -> f32 {
    if last {
        intensity
    } else {
        intensity * ONE_OF_MANY
    }
}

/// The length of the outline of a rounded square of this `side` and corner `radius`.
pub fn outline_length(side: f32, radius: f32) -> f32 {
    let radius = radius.clamp(0., side / 2.);
    4. * (side - 2. * radius) + TAU * radius
}

/// The point at `turn` of the outline of a rounded square of this `side` and corner `radius`, in
/// logical pixels from its top-left corner (y runs down). `turn` is a share of the length of the
/// outline, so a constant step of it is a constant speed along the outline: 0 is the middle of the
/// top edge and it runs clockwise, 0.25 being the middle of the right edge. Any `turn` is taken
/// modulo 1.
pub fn outline_point(side: f32, radius: f32, turn: f32) -> (f32, f32) {
    enum Piece {
        /// Start, direction, length.
        Line((f32, f32), (f32, f32), f32),
        /// Centre, angle at the start (clockwise on screen, from the +x axis).
        Arc((f32, f32), f32),
    }
    let r = radius.clamp(0., side / 2.);
    let straight = side - 2. * r;
    let quarter = FRAC_PI_2 * r;
    let pieces = [
        Piece::Line((side / 2., 0.), (1., 0.), straight / 2.),
        Piece::Arc((side - r, r), -FRAC_PI_2),
        Piece::Line((side, r), (0., 1.), straight),
        Piece::Arc((side - r, side - r), 0.),
        Piece::Line((side - r, side), (-1., 0.), straight),
        Piece::Arc((r, side - r), FRAC_PI_2),
        Piece::Line((0., side - r), (0., -1.), straight),
        Piece::Arc((r, r), PI),
        Piece::Line((r, 0.), (1., 0.), straight / 2.),
    ];
    let mut left = turn.rem_euclid(1.) * outline_length(side, r);
    for piece in pieces {
        match piece {
            Piece::Line(from, direction, length) => {
                if left <= length {
                    return (from.0 + direction.0 * left, from.1 + direction.1 * left);
                }
                left -= length;
            }
            Piece::Arc(center, start) => {
                if left <= quarter {
                    let angle = start + if r > 0. { left / r } else { 0. };
                    return (center.0 + r * angle.cos(), center.1 + r * angle.sin());
                }
                left -= quarter;
            }
        }
    }
    (side / 2., 0.)
}

/// One round mark of an arc: its centre, in logical pixels from the top-left corner of the icon
/// (negative outside it), and its opacity, in [0, 1]. Its diameter is the thickness of the ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub x: f32,
    pub y: f32,
    pub alpha: f32,
}

/// The marks are this far apart, in diameters: close enough to read as a stroke.
const MARK_SPACING: f32 = 0.5;

/// The share of an arc, from its head, that keeps its full opacity; the rest fades to the tail.
pub const TRAIL_FULL: f32 = 0.5;

/// The opacity of the arc `behind` its head (0 at the head, 1 at the tail), as a share of the
/// opacity of the head: full over the first half, then fading to nothing.
pub fn trail(behind: f32) -> f32 {
    let behind = behind.clamp(0., 1.);
    if behind <= TRAIL_FULL {
        1.
    } else {
        1. - (behind - TRAIL_FULL) / (1. - TRAIL_FULL)
    }
}

/// The marks that draw the arc `ring` around a rounded square icon of this `side` and corner
/// `radius`, from its head to its tail. Their centres follow the middle of the stroke; each is as
/// transparent as the arc is at its place (full over the first half behind the head, then fading to
/// nothing at the tail, see [`trail`]), lowered so that the overlap of neighbouring marks adds up to
/// that opacity. A closed ring, an empty one or one without thickness has no marks: a closed ring is
/// one outline, drawn as a border.
pub fn arc_marks(ring: Ring, side: f32, radius: f32) -> impl Iterator<Item = Mark> {
    let sweep = ring.sweep.clamp(0., 360.);
    let drawable = !ring.closed() && sweep > 0. && ring.thickness > 0. && ring.opacity > 0.;
    // The middle of the stroke, half a thickness inside the outer edge, is itself a rounded square.
    let offset = (ring.outset - ring.thickness / 2.).max(0.);
    let side_mid = side + 2. * offset;
    let radius_mid = radius.clamp(0., side / 2.) + offset;
    let spacing = (ring.thickness * MARK_SPACING).max(0.05);
    let count = if drawable {
        (outline_length(side_mid, radius_mid) * sweep / 360. / spacing).ceil() as usize + 1
    } else {
        0
    };
    (0..count).map(move |index| {
        let behind = if count > 1 {
            index as f32 / (count - 1) as f32
        } else {
            0.
        };
        let (x, y) = outline_point(side_mid, radius_mid, (ring.head - sweep * behind) / 360.);
        let alpha = (ring.opacity * trail(behind)).clamp(0., 1.);
        Mark {
            x: x - offset,
            y: y - offset,
            alpha: 1. - (1. - alpha).powf(MARK_SPACING),
        }
    })
}

/// How a [`Ring`] is drawn around an icon of this side and corner radius: the same description for
/// whoever paints it, the Dock or the previews of Settings.
#[derive(Clone, Debug, PartialEq)]
pub enum Stroke {
    /// A closed ring: one bordered rounded square, `left` and `top` from the top-left corner of the
    /// icon (negative outside it), `side` wide, with this corner `radius` and `border`.
    Outline {
        left: f32,
        top: f32,
        side: f32,
        radius: f32,
        border: f32,
    },
    /// An arc: round marks of this `diameter`, from head to tail.
    Marks { diameter: f32, marks: Vec<Mark> },
}

/// The geometry of `ring` around an icon of this `side` and corner `radius`.
pub fn ring_stroke(ring: Ring, side: f32, radius: f32) -> Stroke {
    if ring.closed() {
        let outer = side + 2. * ring.outset;
        return Stroke::Outline {
            left: -ring.outset,
            top: -ring.outset,
            side: outer,
            radius: radius + ring.outset,
            border: ring.thickness.min(outer / 2.),
        };
    }
    Stroke::Marks {
        diameter: ring.thickness,
        marks: arc_marks(ring, side, radius).collect(),
    }
}

/// How far a ring may go from an icon in a Dock without leaving its capsule or reaching a
/// neighbour: the half of the free space `between` two icons, or the free space `to_edge` between an
/// icon and the edge of the capsule, if that is less. Nothing, if the Dock is flush. Give it to
/// [`Response::within`].
pub fn ring_room(between: f32, to_edge: f32) -> f32 {
    between.min(to_edge).max(0.)
}

// ---------------------------------------------------------------------------------------------
// What an icon does when its application takes the focus or a window closes
// ---------------------------------------------------------------------------------------------

/// How long a Pulse of a focus lasts, in milliseconds at the reference tempo (two fifths of it).
pub const FOCUS_PULSE_MS: f32 = 240.;
/// How much of a launch Pulse a focus Pulse swells: 30 % of the unit, 3 px at intensity 1. It draws
/// no halo, which is the sign of a launch.
pub const FOCUS_PULSE_SHARE: f32 = 0.3;
/// How long a Light up lasts, in milliseconds at the reference tempo (a third of it).
pub const LIGHT_UP_MS: f32 = 200.;
/// The opacity of the white veil of a Light up at the top, at intensity 1.
pub const LIGHT_UP_VEIL: f32 = 0.22;
/// The densest veil a Light up ever draws, whatever the intensity.
pub const LIGHT_UP_VEIL_MAX: f32 = 0.5;
/// How long a Lift lasts, in milliseconds at the reference tempo.
pub const LIFT_MS: f32 = 220.;
/// How high a Lift taps up at intensity 1, in logical pixels.
pub const LIFT_HEIGHT: f32 = 4.;
/// The share of a Lift spent rising (ease-out cubic, like the rise of a Rise); the rest settles.
pub const LIFT_RISE_SHARE: f32 = 0.35;
/// How long the ring of a focus Ripple takes, in milliseconds at the reference tempo.
pub const FOCUS_RIPPLE_MS: f32 = 360.;
/// How far the ring of a focus Ripple spreads, in [`LAUNCH_UNIT`]s: 60 % of a launch Ripple's.
pub const FOCUS_RIPPLE_SPREAD: f32 = 0.6;
/// The longest any answer to a focus lasts, in milliseconds at the reference tempo: it ends with the
/// slide of the focus indicator (350 ms).
pub const FOCUS_CAP_MS: f32 = 360.;

/// How long a Fade of a closing window lasts, in milliseconds at the reference tempo (half of it).
pub const CLOSE_FADE_MS: f32 = 300.;
/// How long the icon of an application that leaves the Dock takes to fade out.
pub const CLOSE_FADE_LEAVE_MS: f32 = 180.;
/// How much opacity a Fade dims at the bottom, at intensity 1.
pub const CLOSE_FADE_DIP: f32 = 0.45;
/// The most opacity a Fade or a Sink ever dims.
pub const DIM_MAX: f32 = 0.9;
/// How long a Sink lasts, in milliseconds at the reference tempo.
pub const SINK_MS: f32 = 360.;
/// How long the icon that leaves takes to sink out of the Dock.
pub const SINK_LEAVE_MS: f32 = 220.;
/// How far a Sink goes toward the screen edge at the bottom, at intensity 1, in logical pixels.
pub const SINK_DEPTH: f32 = 7.;
/// How much opacity a Sink dims at the bottom, at intensity 1.
pub const SINK_DIM: f32 = 0.4;
/// How far the icon that leaves sinks, at intensity 1, in logical pixels, and the farthest it goes.
pub const SINK_LEAVE_DEPTH: f32 = 14.;
pub const SINK_LEAVE_MAX: f32 = 20.;
/// How long a Dissolve lasts, in milliseconds at the reference tempo.
pub const DISSOLVE_MS: f32 = 420.;
/// How long the icon that leaves takes to dissolve away.
pub const DISSOLVE_LEAVE_MS: f32 = 300.;
/// The share of the tiles that are gone at the bottom of a Dissolve, at intensity 1.
pub const DISSOLVE_COVER: f32 = 0.7;
/// A Dissolve cuts the icon into this many tiles on a side.
pub const DISSOLVE_GRID: usize = 4;
/// How long a Shrink to dot lasts, in milliseconds at the reference tempo.
pub const DOT_MS: f32 = 380.;
/// How long the icon that leaves takes to collapse into its dot.
pub const DOT_LEAVE_MS: f32 = 260.;
/// How much of its size the icon loses at the bottom of a Shrink to dot, at intensity 1, and the most.
pub const DOT_SHRINK: f32 = 0.8;
pub const DOT_SHRINK_MAX: f32 = 0.88;
/// How far toward the screen edge, in logical pixels, the icon goes to reach its window dot, and the
/// farthest it goes there.
pub const DOT_LIFT: f32 = 18.;
pub const DOT_LIFT_MAX: f32 = 20.;
/// The share of a Shrink to dot spent collapsing; the rest comes back.
pub const DOT_DOWN_SHARE: f32 = 0.55;

/// How an icon is drawn while it answers a focus or a closed window, against its place at rest.
/// Every channel is neutral at rest ([`Pose::REST`]); a pose sets the ones it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Distance from the screen edge, in logical pixels (negative: toward it).
    pub lift: f32,
    /// Distance along the Dock, in logical pixels, toward its end (to the right on a horizontal Dock,
    /// downward on a vertical one): the shake of a Wiggle.
    pub slide: f32,
    /// Pixels added to the side of the icon.
    pub grow: f32,
    /// Size of the icon about its centre, 1 at rest.
    pub scale: f32,
    /// Opacity of the icon, 1 at rest.
    pub opacity: f32,
    /// Opacity of a white veil over the icon, in [0, 1].
    pub veil: f32,
    /// How round the icon has become, from its own corners (0) to a circle (1).
    pub round: f32,
    /// How much the icon has turned into the dot of its window, from 0 to 1: the colour of the dot
    /// replaces that of the icon.
    pub collapse: f32,
    /// The share of the tiles of the icon that are gone (see [`dissolve_tile`]), from 0 to 1.
    pub dissolved: f32,
    /// A stroke around the icon.
    pub ring: Option<Ring>,
}

impl Pose {
    /// The icon at rest, with nothing around it.
    pub const REST: Self = Self {
        lift: 0.,
        slide: 0.,
        grow: 0.,
        scale: 1.,
        opacity: 1.,
        veil: 0.,
        round: 0.,
        collapse: 0.,
        dissolved: 0.,
        ring: None,
    };

    /// Is the icon at rest?
    pub fn at_rest(&self) -> bool {
        *self == Self::REST
    }

    /// The icon is gone: nothing of it is left to draw.
    pub fn gone(&self) -> bool {
        self.opacity <= 0. || self.scale <= 0. || self.dissolved >= 1.
    }

    /// Two answers at once (a click that presses the icon of an application whose window closes):
    /// the moves add up, the sizes and opacities multiply, the other channels keep the stronger.
    pub fn with(self, other: Self) -> Self {
        Self {
            lift: self.lift + other.lift,
            slide: self.slide + other.slide,
            grow: self.grow + other.grow,
            scale: self.scale * other.scale,
            opacity: self.opacity * other.opacity,
            veil: self.veil.max(other.veil),
            round: self.round.max(other.round),
            collapse: self.collapse.max(other.collapse),
            dissolved: self.dissolved.max(other.dissolved),
            ring: self.ring.or(other.ring),
        }
    }
}

impl Default for Pose {
    fn default() -> Self {
        Self::REST
    }
}

impl From<Look> for Pose {
    fn from(look: Look) -> Self {
        Self {
            scale: look.scale,
            opacity: look.opacity,
            ..Self::REST
        }
    }
}

/// Smoothstep of `x` between `from` and `to`.
fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from).max(1e-6)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// The two legs of an answer that goes and comes back: down by an ease-in over the first `split` of
/// the progress `p`, back by a cubic ease-out over the rest. 0 at both ends, 1 at the bottom.
fn legs(p: f32, split: f32) -> f32 {
    let p = p.clamp(0., 1.);
    if p < split {
        ease_in(p / split)
    } else {
        1. - ease_out((p - split) / (1. - split))
    }
}

/// How much a Pulse swells at `phase` of its cycle, in logical pixels: `share` of the launch unit
/// (`unit`, already scaled by the intensity) times the sine swell. A launch swells by the whole unit
/// and draws a halo; a focus swells by [`FOCUS_PULSE_SHARE`] of it and draws none.
fn pulse_grow(unit: f32, share: f32, phase: f32) -> f32 {
    unit * share * swell(phase)
}

/// The ring of a Ripple at `phase` of its cycle: it spreads by `wanted` logical pixels at most, held
/// by the `room` it has (ease-out cubic), and fades quadratically. A launch sends rings out again and
/// again over [`RIPPLE_SPREAD`] units; a focus sends one over [`FOCUS_RIPPLE_SPREAD`].
fn ripple_ring(wanted: f32, room: f32, phase: f32) -> Option<Ring> {
    let reach = wanted.min(room.clamp(0., RING_REACH));
    let outset = reach * ease_out(phase);
    (reach > 0.).then(|| Ring {
        outset,
        thickness: RING_THICKNESS * (1. + 2. * outset / RING_ICON),
        opacity: RIPPLE_OPACITY * (1. - phase) * (1. - phase),
        head: 0.,
        sweep: 360.,
    })
}

/// The fade of a Fade, wherever it is: the icon of an application that leaves the Dock with a closed
/// window, an icon that is unpinned, the cells of a group that is ungrouped (cubic ease-out, from 0
/// to 1 as the icon goes).
pub fn fade_out(progress: f32) -> f32 {
    ease_out(progress)
}

/// How long the answer to a focus lasts, in milliseconds at the reference tempo; zero for None.
/// Never more than [`FOCUS_CAP_MS`].
pub fn focus_ms(animation: FocusAnimation) -> f32 {
    match animation {
        FocusAnimation::Press => PRESS_MS,
        FocusAnimation::Pulse => FOCUS_PULSE_MS,
        FocusAnimation::LightUp => LIGHT_UP_MS,
        FocusAnimation::Lift => LIFT_MS,
        FocusAnimation::Ripple => FOCUS_RIPPLE_MS,
        FocusAnimation::None => 0.,
    }
}

/// How an icon answers a focus `elapsed_ms` (reference time) after it was taken, at this
/// `intensity`; `room` is how far a ring may go (see [`Response::within`]). Rest before and after.
///
/// - Press: the icon sinks toward the screen edge by [`PRESS_DEPTH`] and comes back (a parabola).
/// - Pulse: the icon swells once by [`FOCUS_PULSE_SHARE`] of the unit (a sine), without a halo.
/// - Light up: a white veil of [`LIGHT_UP_VEIL`] rises and falls (a sine); nothing moves.
/// - Lift: the icon taps up by [`LIFT_HEIGHT`] (ease-out cubic over [`LIFT_RISE_SHARE`]), then
///   settles (smoothstep).
/// - Ripple: one ring spreads by [`FOCUS_RIPPLE_SPREAD`] of the unit and fades.
pub fn focus_pose_at(
    animation: FocusAnimation,
    elapsed_ms: f32,
    intensity: f32,
    room: f32,
) -> Pose {
    let total = focus_ms(animation);
    if total <= 0. || elapsed_ms < 0. || elapsed_ms >= total {
        return Pose::REST;
    }
    let p = elapsed_ms / total;
    let intensity = intensity.max(0.);
    let unit = LAUNCH_UNIT * intensity;
    match animation {
        FocusAnimation::None => Pose::REST,
        FocusAnimation::Press => Pose {
            lift: -press_depth(intensity) * parabola(p),
            ..Pose::REST
        },
        FocusAnimation::Pulse => Pose {
            grow: pulse_grow(unit, FOCUS_PULSE_SHARE, p),
            ..Pose::REST
        },
        FocusAnimation::LightUp => Pose {
            veil: (LIGHT_UP_VEIL * intensity).min(LIGHT_UP_VEIL_MAX) * swell(p),
            ..Pose::REST
        },
        FocusAnimation::Lift => {
            let shape = if p < LIFT_RISE_SHARE {
                ease_out(p / LIFT_RISE_SHARE)
            } else {
                1. - smooth(LIFT_RISE_SHARE, 1., p)
            };
            Pose {
                lift: LIFT_HEIGHT * intensity * shape,
                ..Pose::REST
            }
        }
        FocusAnimation::Ripple => Pose {
            ring: ripple_ring(FOCUS_RIPPLE_SPREAD * unit, room, p),
            ..Pose::REST
        },
    }
}

/// How long the icon that stays answers a closed window, in milliseconds at the reference tempo;
/// zero for None.
pub fn close_ms(animation: CloseAnimation) -> f32 {
    match animation {
        CloseAnimation::Deflate => DEFLATE_MS,
        CloseAnimation::Fade => CLOSE_FADE_MS,
        CloseAnimation::Sink => SINK_MS,
        CloseAnimation::Dissolve => DISSOLVE_MS,
        CloseAnimation::ShrinkToDot => DOT_MS,
        CloseAnimation::None => 0.,
    }
}

/// How long the icon of an application that leaves the Dock takes to go, in milliseconds at the
/// reference tempo: its own, shorter leg (each animation has its own way out).
pub fn leave_leg_ms(animation: CloseAnimation) -> f32 {
    match animation {
        CloseAnimation::Deflate => DEFLATE_LEG_MS,
        CloseAnimation::Fade => CLOSE_FADE_LEAVE_MS,
        CloseAnimation::Sink => SINK_LEAVE_MS,
        CloseAnimation::Dissolve => DISSOLVE_LEAVE_MS,
        CloseAnimation::ShrinkToDot => DOT_LEAVE_MS,
        CloseAnimation::None => 0.,
    }
}

/// How long the icon that leaves stays in its layout, in milliseconds at the reference tempo: its
/// leg (less the 20 ms before the neighbours start to close up), then [`CLOSE_UP_MS`].
pub fn leave_total_ms(animation: CloseAnimation) -> f32 {
    close_up_after_ms(animation) + CLOSE_UP_MS
}

/// When the neighbours of an icon that leaves start to close up the room it took, in milliseconds
/// after its window closed (reference time): 20 ms before the icon has gone.
pub fn close_up_after_ms(animation: CloseAnimation) -> f32 {
    (leave_leg_ms(animation) - 20.).max(0.)
}

/// What remains of the room that icon takes in the layout, from 1 to 0, `elapsed_ms` (reference time)
/// after its last window closed.
pub fn room_after(animation: CloseAnimation, elapsed_ms: f32) -> f32 {
    1. - ease_out((elapsed_ms - close_up_after_ms(animation)) / CLOSE_UP_MS)
}

/// How the icon that stays answers a closed window `elapsed_ms` (reference time) after it closed.
/// `strength` is the intensity of the Effect, times [`ONE_OF_MANY`] for a window among several
/// ([`strength`]). The icon goes and comes back, rest before and after.
///
/// - Deflate: see [`deflate_at`].
/// - Fade: the icon dims by [`CLOSE_FADE_DIP`] (a sine); its size does not change.
/// - Sink: the icon sinks by [`SINK_DEPTH`] toward the screen edge and dims by [`SINK_DIM`] (the
///   Deflate profile: ease-in down, ease-out back).
/// - Dissolve: [`DISSOLVE_COVER`] of the tiles of the icon are gone at the bottom (same profile).
/// - Shrink to dot: the icon collapses by [`DOT_SHRINK`] toward the place of its window dot, grows
///   round and takes the colour of the dot, over [`DOT_DOWN_SHARE`] of the time, then comes back.
pub fn close_pose_at(animation: CloseAnimation, elapsed_ms: f32, strength: f32) -> Pose {
    let total = close_ms(animation);
    if total <= 0. || elapsed_ms < 0. || elapsed_ms >= total {
        return Pose::REST;
    }
    let p = elapsed_ms / total;
    let strength = strength.max(0.);
    match animation {
        CloseAnimation::None => Pose::REST,
        CloseAnimation::Deflate => deflate_at(elapsed_ms, strength).into(),
        CloseAnimation::Fade => Pose {
            opacity: 1. - (CLOSE_FADE_DIP * strength).min(DIM_MAX) * swell(p),
            ..Pose::REST
        },
        CloseAnimation::Sink => {
            let depth = legs(p, 0.5);
            Pose {
                lift: -SINK_DEPTH * strength * depth,
                opacity: 1. - (SINK_DIM * strength).min(DIM_MAX) * depth,
                ..Pose::REST
            }
        }
        CloseAnimation::Dissolve => Pose {
            dissolved: (DISSOLVE_COVER * strength).min(1.) * legs(p, 0.5),
            ..Pose::REST
        },
        CloseAnimation::ShrinkToDot => {
            let amount = (DOT_SHRINK * strength).min(DOT_SHRINK_MAX);
            let depth = legs(p, DOT_DOWN_SHARE);
            let collapse = (depth * amount / DOT_SHRINK).clamp(0., 1.);
            Pose {
                scale: 1. - amount * depth,
                lift: -(DOT_LIFT * collapse).min(DOT_LIFT_MAX),
                round: (depth * amount / 0.7).clamp(0., 1.),
                collapse,
                opacity: 1. - 0.25 * collapse,
                ..Pose::REST
            }
        }
    }
}

/// How the icon of an application that leaves the Dock is drawn `elapsed_ms` (reference time) after
/// its last window closed: the same gesture as [`close_pose_at`], on a leg of its own that goes on to
/// nothing instead of coming back. The icon is gone ([`Pose::gone`]) at the end of the leg, and stays
/// so.
pub fn leave_pose_at(animation: CloseAnimation, elapsed_ms: f32, intensity: f32) -> Pose {
    let leg = leave_leg_ms(animation);
    let intensity = intensity.max(0.);
    if leg <= 0. {
        return Pose {
            opacity: 0.,
            ..Pose::REST
        };
    }
    let q = (elapsed_ms / leg).clamp(0., 1.);
    match animation {
        CloseAnimation::None => Pose {
            opacity: 0.,
            ..Pose::REST
        },
        CloseAnimation::Deflate => leave_at(elapsed_ms, intensity).into(),
        CloseAnimation::Fade => Pose {
            opacity: 1. - fade_out(q),
            ..Pose::REST
        },
        CloseAnimation::Sink => {
            let e = ease_in(q);
            Pose {
                lift: -(SINK_LEAVE_DEPTH * intensity).min(SINK_LEAVE_MAX) * e,
                opacity: 1. - e,
                ..Pose::REST
            }
        }
        CloseAnimation::Dissolve => Pose {
            dissolved: ease_in(q),
            ..Pose::REST
        },
        CloseAnimation::ShrinkToDot => {
            let e = ease_in(q);
            Pose {
                scale: 1. - e,
                lift: -DOT_LIFT * e,
                round: (e / 0.7).clamp(0., 1.),
                collapse: (e * 1.25).clamp(0., 1.),
                opacity: 1. - smooth(0.6, 1., q),
                ..Pose::REST
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// What an icon does while its application asks for attention
// ---------------------------------------------------------------------------------------------

/// The default period of the attention animation, in milliseconds: what the halo of the Effect
/// `gloof-dock-attention` always pulsed with, which Dock app response took over.
pub const ATTENTION_PERIOD_MS: f32 = 1_100.;
/// The shortest and the longest period, in milliseconds.
pub const ATTENTION_PERIOD_RANGE: (f32, f32) = (200., 5_000.);
/// The rest an animation that beats (a hop, a shake, a ring) keeps before the next beat at the
/// least, in milliseconds: the period is never shorter than a beat and this rest. Never a loop with
/// no pause, however short the period asked for is.
pub const ATTENTION_REST_MS: f32 = 250.;
/// The opacity of the steady halo that tells attention when nothing may move (Windows animations
/// off): the pulse of a Glow at about two thirds of its way up.
pub const ATTENTION_STILL_GLOW: f32 = 0.7;
/// The opacity of a Dot at its dimmest; it blinks between this and full opacity.
pub const ATTENTION_DOT_FLOOR: f32 = 0.3;
/// How much of a launch Pulse an attention Pulse swells: 40 % of the unit, 4 px at intensity 1 (a
/// little more than the 30 % of a focus Pulse, which is over in a moment: this one is looked at).
pub const ATTENTION_PULSE_SHARE: f32 = 0.4;
/// How long the two hops of a Bounce take, in milliseconds.
pub const ATTENTION_BOUNCE_MS: f32 = 540.;
/// The share of a Bounce spent on its first hop.
pub const ATTENTION_BOUNCE_FIRST: f32 = 0.6;
/// How high the second hop of a Bounce goes, in shares of the first (which is a unit at intensity
/// 1: the hop of a launch).
pub const ATTENTION_BOUNCE_SECOND: f32 = 0.4;
/// How long a Wiggle shakes, in milliseconds.
pub const ATTENTION_WIGGLE_MS: f32 = 420.;
/// How many times a Wiggle goes to and fro in that time.
pub const ATTENTION_WIGGLE_SWINGS: f32 = 3.;
/// How far a Wiggle shakes the icon at intensity 1, in logical pixels, at the start of the shake
/// (it fades out linearly).
pub const ATTENTION_WIGGLE_PX: f32 = 3.;
/// How long the ring of a Ring takes to spread and fade, in milliseconds.
pub const ATTENTION_RING_MS: f32 = 800.;
/// The opacity of the white veil of a Breathe at the top, at intensity 1.
pub const ATTENTION_BREATHE_VEIL: f32 = 0.26;
/// The side of the dot of a Dot, as a share of the side of the icon (9 px of 32).
pub const ATTENTION_DOT_SIZE: f32 = 0.28;

impl AttentionAnimation {
    /// Does the animation beat (a hop, a shake, a ring: it plays for a while, then rests until the
    /// next beat) rather than breathe without a pause?
    pub fn beats(self) -> bool {
        matches!(self, Self::Bounce | Self::Wiggle | Self::Ring)
    }

    /// How long one beat of the animation lasts, in milliseconds; zero for the animations that
    /// breathe without a pause (Glow, Pulse, Breathe, Dot) and for None.
    pub fn beat_ms(self) -> f32 {
        match self {
            Self::Bounce => ATTENTION_BOUNCE_MS,
            Self::Wiggle => ATTENTION_WIGGLE_MS,
            Self::Ring => ATTENTION_RING_MS,
            _ => 0.,
        }
    }

    /// Does the animation draw something the attention colour tints (the halo, the ring, the dot)?
    pub fn tints(self) -> bool {
        matches!(self, Self::Glow | Self::Ring | Self::Dot)
    }

    /// The animation that is really drawn, given the `room` a ring has in the Dock
    /// ([`Response::within`]) and whether nothing may move:
    ///
    /// - A Ring with no room around the icon (a Dock whose icons touch) would show nothing, and
    ///   attention carries information: it is a Glow then.
    /// - With Windows animations off a Dot stays a steady dot, and every other animation is a steady
    ///   halo ([`attention_still`]): attention is never told by nothing, but nothing moves.
    ///
    /// None stays None.
    pub fn drawn(self, room: f32, reduced: bool) -> Self {
        match self {
            Self::None => Self::None,
            Self::Dot => Self::Dot,
            _ if reduced => Self::Glow,
            Self::Ring if room < 1. => Self::Glow,
            other => other,
        }
    }
}

/// How an icon is drawn while its application asks for attention, against its place at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttentionPose {
    /// What moves, grows, brightens or rings the icon: its `lift` (Bounce), `slide` (Wiggle), `grow`
    /// (Pulse), `veil` (Breathe) and `ring` (Ring).
    pub pose: Pose,
    /// Opacity of the halo around the icon, in [0, 1] (Glow).
    pub glow: f32,
    /// Opacity of the dot on a corner of the icon, in [0, 1] (Dot).
    pub dot: f32,
}

impl AttentionPose {
    /// The icon at rest, with nothing around it.
    pub const REST: Self = Self {
        pose: Pose::REST,
        glow: 0.,
        dot: 0.,
    };

    /// Is the icon at rest, with nothing around it?
    pub fn at_rest(&self) -> bool {
        *self == Self::REST
    }
}

impl Default for AttentionPose {
    fn default() -> Self {
        Self::REST
    }
}

/// What the animation does next, for whoever decides when to draw the next frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AttentionBeat {
    /// Something moves: a frame is due at once (and again, while it lasts).
    Moving,
    /// The icon rests between two beats: nothing changes for this many milliseconds, then a frame
    /// is due. Nothing needs to be drawn in between.
    Resting(f32),
    /// Nothing moves and nothing will: no animation.
    Still,
}

/// The steady mark that tells attention when nothing may move, for an animation already
/// [`AttentionAnimation::drawn`] as such: a steady dot for a Dot, a steady halo for everything else,
/// nothing for None.
pub fn attention_still(animation: AttentionAnimation) -> AttentionPose {
    match animation {
        AttentionAnimation::None => AttentionPose::REST,
        AttentionAnimation::Dot => AttentionPose {
            dot: 1.,
            ..AttentionPose::REST
        },
        _ => AttentionPose {
            glow: ATTENTION_STILL_GLOW,
            ..AttentionPose::REST
        },
    }
}

impl Response {
    /// How long one cycle of the animation lasts, in milliseconds: the `period_ms` asked for (held
    /// in [`ATTENTION_PERIOD_RANGE`]), but for an animation that beats never less than a beat and
    /// [`ATTENTION_REST_MS`] of rest. Zero for None.
    pub fn attention_cycle_ms(&self, animation: AttentionAnimation, period_ms: f32) -> f32 {
        if animation == AttentionAnimation::None {
            return 0.;
        }
        let period = period_ms.clamp(ATTENTION_PERIOD_RANGE.0, ATTENTION_PERIOD_RANGE.1);
        if animation.beats() {
            period.max(animation.beat_ms() + ATTENTION_REST_MS)
        } else {
            period
        }
    }

    /// The pose of `animation` `elapsed_ms` after the application began to ask for attention, a pure
    /// function of time that repeats every [`Response::attention_cycle_ms`] and starts and ends each
    /// cycle at rest. The intensity scales the swell, the hop, the shake, the ring and the veil; the
    /// halo and the dot keep their size.
    ///
    /// - Glow: the halo pulses between nothing and full (a sine, [`swell`]) over the whole cycle.
    /// - Pulse: the icon swells by [`ATTENTION_PULSE_SHARE`] of the unit (a sine), without a halo.
    /// - Bounce: the icon hops by one unit then by [`ATTENTION_BOUNCE_SECOND`] of it (parabolas, over
    ///   [`ATTENTION_BOUNCE_MS`]), then rests.
    /// - Ring: a ring spreads by [`RIPPLE_SPREAD`] units as far as the room it has and fades, over
    ///   [`ATTENTION_RING_MS`] ([`ripple_ring`], the pose of a Ripple), then rests.
    /// - Wiggle: the icon shakes along the Dock by [`ATTENTION_WIGGLE_PX`], [`ATTENTION_WIGGLE_SWINGS`]
    ///   times to and fro and dying out, over [`ATTENTION_WIGGLE_MS`], then rests.
    /// - Breathe: a white veil of [`ATTENTION_BREATHE_VEIL`] rises and falls (a sine) over the cycle;
    ///   nothing moves.
    /// - Dot: a dot blinks between [`ATTENTION_DOT_FLOOR`] and full opacity (a sine).
    /// - None: the icon stays at rest.
    pub fn attention(
        &self,
        animation: AttentionAnimation,
        elapsed_ms: f32,
        period_ms: f32,
    ) -> AttentionPose {
        let cycle = self.attention_cycle_ms(animation, period_ms);
        if cycle <= 0. {
            return AttentionPose::REST;
        }
        let t = elapsed_ms.max(0.) % cycle;
        let phase = t / cycle;
        let unit = self.unit();
        let intensity = self.intensity.max(0.);
        let beat = animation.beat_ms();
        let moving = |pose: Pose| AttentionPose {
            pose,
            ..AttentionPose::REST
        };
        match animation {
            AttentionAnimation::None => AttentionPose::REST,
            AttentionAnimation::Glow => AttentionPose {
                glow: swell(phase),
                ..AttentionPose::REST
            },
            AttentionAnimation::Pulse => moving(Pose {
                grow: pulse_grow(unit, ATTENTION_PULSE_SHARE, phase),
                ..Pose::REST
            }),
            AttentionAnimation::Bounce => {
                let first = ATTENTION_BOUNCE_FIRST * beat;
                let lift = if t < first {
                    unit * parabola(t / first)
                } else if t < beat {
                    unit * ATTENTION_BOUNCE_SECOND * parabola((t - first) / (beat - first))
                } else {
                    0.
                };
                moving(Pose { lift, ..Pose::REST })
            }
            AttentionAnimation::Ring => moving(Pose {
                ring: (t < beat)
                    .then(|| ripple_ring(RIPPLE_SPREAD * unit, self.room, t / beat))
                    .flatten(),
                ..Pose::REST
            }),
            AttentionAnimation::Wiggle => {
                let slide = if t < beat {
                    let p = t / beat;
                    ATTENTION_WIGGLE_PX
                        * intensity
                        * (1. - p)
                        * (TAU * ATTENTION_WIGGLE_SWINGS * p).sin()
                } else {
                    0.
                };
                moving(Pose {
                    slide,
                    ..Pose::REST
                })
            }
            AttentionAnimation::Breathe => moving(Pose {
                veil: (ATTENTION_BREATHE_VEIL * intensity).min(LIGHT_UP_VEIL_MAX) * swell(phase),
                ..Pose::REST
            }),
            AttentionAnimation::Dot => AttentionPose {
                dot: ATTENTION_DOT_FLOOR + (1. - ATTENTION_DOT_FLOOR) * swell(phase),
                ..AttentionPose::REST
            },
        }
    }

    /// What the animation does next `elapsed_ms` after the application began to ask for attention:
    /// it moves, it rests until the next beat, or there is none (see [`AttentionBeat`]). An
    /// animation that does not beat moves for as long as attention lasts.
    pub fn attention_beat(
        &self,
        animation: AttentionAnimation,
        elapsed_ms: f32,
        period_ms: f32,
    ) -> AttentionBeat {
        let cycle = self.attention_cycle_ms(animation, period_ms);
        if cycle <= 0. {
            return AttentionBeat::Still;
        }
        if !animation.beats() {
            return AttentionBeat::Moving;
        }
        let t = elapsed_ms.max(0.) % cycle;
        if t < animation.beat_ms() {
            AttentionBeat::Moving
        } else {
            AttentionBeat::Resting(cycle - t)
        }
    }
}

/// How one tile of a Dissolve is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileLook {
    /// Opacity of the tile, in [0, 1].
    pub alpha: f32,
    /// How far the tile has drifted from its place, in logical pixels (right, down).
    pub dx: f32,
    pub dy: f32,
}

/// The threshold of tile `index` of a Dissolve: the tiles go in a fixed order, none after the same
/// neighbour twice (a permutation of the sixteen).
fn dissolve_threshold(index: usize) -> f32 {
    ((index * 7 + 3) % (DISSOLVE_GRID * DISSOLVE_GRID)) as f32
        / (DISSOLVE_GRID * DISSOLVE_GRID) as f32
}

/// How tile `index` (row by row, [`DISSOLVE_GRID`] on a side) of an icon `side` px wide is drawn when
/// `dissolved` of the tiles are gone: it fades out in its turn, drifting away from the centre of the
/// icon and a little up as it does.
pub fn dissolve_tile(dissolved: f32, index: usize, side: f32) -> TileLook {
    let faded = ((dissolved - dissolve_threshold(index) * 0.55) / 0.45).clamp(0., 1.);
    let alpha = 1. - faded;
    let alpha = alpha * alpha * (3. - 2. * alpha);
    let cell = side / DISSOLVE_GRID as f32;
    let (column, row) = (index % DISSOLVE_GRID, index / DISSOLVE_GRID);
    let x = -side / 2. + (column as f32 + 0.5) * cell;
    let y = -side / 2. + (row as f32 + 0.5) * cell;
    let distance = x.hypot(y).max(1e-3);
    let scale = side / RING_ICON;
    let drift = 3. * scale * (1. - alpha);
    TileLook {
        alpha,
        dx: x / distance * drift,
        dy: y / distance * drift - 1.5 * scale * (1. - alpha),
    }
}

// ---------------------------------------------------------------------------------------------
// What an icon or a group leaves behind (Unpin and Ungroup)
// ---------------------------------------------------------------------------------------------

/// Cubic ease-in `t³` of a progress from 0 to 1.
pub fn ease_in_cubic(progress: f32) -> f32 {
    progress.clamp(0., 1.).powi(3)
}

/// `progress` rescaled to the span `from`..`to` of an animation, from 0 to 1.
pub fn span(progress: f32, from: f32, to: f32) -> f32 {
    ((progress - from) / (to - from).max(1e-3)).clamp(0., 1.)
}

/// A tiny deterministic jitter in [-1, 1] for particle `index`: the same animation every frame.
pub fn jitter(index: u32, salt: u32) -> f32 {
    let x = (index.wrapping_mul(2_654_435_761) ^ salt.wrapping_mul(40_503)) % 2_000;
    x as f32 / 1_000. - 1.
}

/// The colours of Burn: flames keep their own, whatever the Effect colour.
pub const FLAMES: [Rgba; 3] = [
    Rgba::new(1., 0.83, 0.42, 1.),
    Rgba::new(1., 0.55, 0.1, 1.),
    Rgba::new(0.93, 0.27, 0.12, 1.),
];

/// What colour a [`Piece`] is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    /// The colour of the Effect.
    Effect,
    /// White: a flash, the core of a spark.
    White,
    /// One of the [`FLAMES`].
    Flame(usize),
}

/// Which picture a [`Piece::Picture`] shows: the icon that leaves, or one of the cells of a group
/// (the small icons its tile shows, four at most).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    Icon,
    Cell(usize),
}

/// One thing a pose draws, in logical pixels of the window that shows it (y runs down). Centres are
/// the centres of the pieces; angles are in radians, tilts in degrees (clockwise on screen).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Piece {
    /// A disc.
    Dot {
        x: f32,
        y: f32,
        radius: f32,
        tint: Tint,
        alpha: f32,
    },
    /// A rounded bar, turned `angle`.
    Bar {
        x: f32,
        y: f32,
        length: f32,
        thick: f32,
        angle: f32,
        tint: Tint,
        alpha: f32,
    },
    /// A circle outline.
    Ring {
        x: f32,
        y: f32,
        radius: f32,
        border: f32,
        tint: Tint,
        alpha: f32,
    },
    /// The frame of a group tile: a bordered rounded square with a faint fill of its colour.
    Frame {
        x: f32,
        y: f32,
        side: f32,
        radius: f32,
        border: f32,
        tint: Tint,
        alpha: f32,
        fill: f32,
    },
    /// A picture `side` wide (before `scale`), turned `tilt` degrees and faded.
    Picture {
        subject: Subject,
        side: f32,
        x: f32,
        y: f32,
        scale: f32,
        tilt: f32,
        opacity: f32,
    },
    /// What is left of the icon while it burns: its bottom part, `height` high, of the whole
    /// picture `side` wide; its top left corner is (`x`, `y`).
    Remains {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        side: f32,
    },
    /// A shard of the icon: the quarter (`quarter.0` column, `quarter.1` row) of the picture,
    /// `half` wide, its top left corner at (`x`, `y`).
    Shard {
        quarter: (f32, f32),
        x: f32,
        y: f32,
        half: f32,
        side: f32,
        tilt: f32,
        opacity: f32,
    },
}

/// Where and how large the icon or the group that leaves is, and the Effect's own tuning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vanishing {
    /// The centre of the icon as it was drawn when the action started.
    pub center: (f32, f32),
    /// Its side.
    pub size: f32,
    /// How many puffs, embers, sparks or shards (at least one).
    pub particles: u32,
    /// How far the particles travel from the icon.
    pub spread: f32,
}

fn dot(radius: f32, tint: Tint, alpha: f32, x: f32, y: f32) -> Piece {
    Piece::Dot {
        x,
        y,
        radius,
        tint,
        alpha,
    }
}

fn bar(length: f32, thick: f32, angle: f32, tint: Tint, alpha: f32, x: f32, y: f32) -> Piece {
    Piece::Bar {
        x,
        y,
        length,
        thick,
        angle,
        tint,
        alpha,
    }
}

/// A picture, unless it is too faint or too small to be seen.
fn picture(
    subject: Subject,
    side: f32,
    x: f32,
    y: f32,
    scale: f32,
    tilt: f32,
    opacity: f32,
) -> Option<Piece> {
    if opacity <= 0.01 || scale <= 0.01 {
        return None;
    }
    Some(Piece::Picture {
        subject,
        side,
        x,
        y,
        scale,
        tilt,
        opacity: opacity.clamp(0., 1.),
    })
}

/// The icon that is unpinned at `p` of the animation (0 when it is released, 1 when it is over):
/// the pieces of the preset, from the back to the front.
pub fn unpin_pieces(preset: UnpinAnimation, p: f32, vanishing: &Vanishing) -> Vec<Piece> {
    let (cx, cy) = vanishing.center;
    let (s, n, spread) = (vanishing.size, vanishing.particles.max(1), vanishing.spread);
    let color = Tint::Effect;
    let mut out = Vec::new();
    match preset {
        UnpinAnimation::Fade | UnpinAnimation::None => {
            let fade = fade_out(p);
            out.extend(picture(
                Subject::Icon,
                s,
                cx,
                cy,
                1. - 0.15 * fade,
                0.,
                1. - fade,
            ));
        }
        UnpinAnimation::Poof => {
            // The icon pops away during the first third, the smoke drifts and fades.
            let pop = span(p, 0., 0.3);
            let drift = ease_out(p);
            let fade = (1. - p).powf(1.4);
            out.push(dot(
                s * (0.2 + 0.25 * drift),
                color,
                0.7 * fade * fade,
                cx,
                cy,
            ));
            for index in 0..n {
                let angle = TAU * index as f32 / n as f32 + 0.35;
                let far = if index % 2 == 0 { 1. } else { 0.75 };
                let reach = spread * drift * far;
                let radius = s * (0.12 + 0.14 * drift) * if index % 2 == 0 { 1. } else { 0.8 };
                out.push(dot(
                    radius,
                    color,
                    0.85 * fade,
                    cx + angle.cos() * reach,
                    cy + angle.sin() * reach,
                ));
            }
            out.extend(picture(
                Subject::Icon,
                s,
                cx,
                cy,
                1. - pop * pop,
                0.,
                1. - pop,
            ));
        }
        UnpinAnimation::Burn => {
            // The icon burns from the top down while embers rise from the burning edge.
            let burn = ease_in_cubic(span(p, 0., 0.85));
            let left = s * (1. - burn);
            if left > 0.5 {
                out.push(Piece::Remains {
                    x: cx - s / 2.,
                    y: cy + s / 2. - left,
                    width: s,
                    height: left,
                    side: s,
                });
            }
            let front = cy + s / 2. - left;
            if burn < 1. {
                out.push(bar(s * 0.9, 3., 0., Tint::Flame(1), 0.9, cx, front));
                out.push(bar(s * 0.7, 6., 0., Tint::Flame(0), 0.35, cx, front - 2.));
            }
            for index in 0..n * 2 {
                let born = index as f32 / (n * 2) as f32 * 0.8;
                let life = span(p, born, born + 0.45);
                if life <= 0. || life >= 1. {
                    continue;
                }
                let x = cx + jitter(index, 1) * s * 0.45 + jitter(index, 2) * spread * 0.3 * life;
                let y = cy + s / 2. - s * born / 0.8 - spread * 1.4 * ease_out(life);
                let ember = Tint::Flame((index % 3) as usize);
                out.push(dot(2.2 * (1. - life) + 0.8, ember, 1. - life, x, y));
            }
        }
        UnpinAnimation::Zap => {
            // A white flash, sparks crackling out, and the icon shrinking to a point.
            let flash = 1. - span(p, 0.05, 0.25);
            let shrink = ease_in_cubic(span(p, 0.1, 0.55));
            out.extend(picture(Subject::Icon, s, cx, cy, 1. - shrink, 0., 1.));
            if flash > 0. && shrink < 1. {
                out.push(dot(
                    s * 0.55 * (1. - shrink * 0.8),
                    Tint::White,
                    0.65 * flash,
                    cx,
                    cy,
                ));
            }
            let flicker = ((p * 40.).floor() as u32) % 2;
            for index in 0..n {
                if (index + flicker).is_multiple_of(2) && p > 0.6 {
                    continue;
                }
                let angle = TAU * index as f32 / n as f32 + jitter(index, 3) * 0.4;
                let reach = s * 0.35
                    + spread * ease_out(span(p, 0., 0.5)) * (0.7 + 0.3 * jitter(index, 4).abs());
                let length = spread * 0.35 * (1. - p) + 3.;
                let (x, y) = (cx + angle.cos() * reach, cy + angle.sin() * reach);
                out.push(bar(
                    length,
                    2.,
                    angle + 0.5 * jitter(index, 5),
                    color,
                    1. - p,
                    x,
                    y,
                ));
                out.push(dot(
                    1.6,
                    Tint::White,
                    1. - p,
                    x + angle.cos() * length / 2.,
                    y + angle.sin() * length / 2.,
                ));
            }
        }
        UnpinAnimation::Pop => {
            // The icon swells like a bubble, bursts, and droplets fly off a fading ring.
            let swell = ease_out(span(p, 0., 0.35));
            if p < 0.35 {
                out.extend(picture(Subject::Icon, s, cx, cy, 1. + 0.3 * swell, 0., 1.));
            }
            let burst = span(p, 0.35, 1.);
            if burst > 0. {
                let ring = s * 0.65 + spread * ease_out(burst) * 0.6;
                out.push(Piece::Ring {
                    x: cx,
                    y: cy,
                    radius: ring,
                    border: 2.,
                    tint: color,
                    alpha: 0.8 * (1. - burst),
                });
                for index in 0..n {
                    let angle = TAU * index as f32 / n as f32;
                    let reach = s * 0.6 + spread * ease_out(burst);
                    out.push(dot(
                        2.6 * (1. - burst) + 1.,
                        color,
                        1. - burst,
                        cx + angle.cos() * reach,
                        cy + angle.sin() * reach,
                    ));
                }
            }
        }
        UnpinAnimation::Swirl => {
            // The icon spins away into the distance, sparkles spiralling in after it.
            let away = ease_in_cubic(p);
            out.extend(picture(
                Subject::Icon,
                s,
                cx,
                cy,
                1. - away,
                540. * away,
                1. - p * p,
            ));
            for index in 0..n {
                let angle = TAU * index as f32 / n as f32 + 2. * TAU * p;
                let reach = (s * 0.6 + spread * 0.6) * (1. - ease_out(p));
                out.push(dot(
                    1.8 + 1.2 * (1. - p),
                    color,
                    (1. - p) * 0.9,
                    cx + angle.cos() * reach,
                    cy + angle.sin() * reach,
                ));
            }
        }
        UnpinAnimation::Shatter => {
            // The icon breaks into four shards that fly apart and fall, with splinters.
            let fly = ease_out(p);
            let fall = p * p * spread * 1.2;
            let half = s / 2.;
            for (index, (qx, qy)) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)]
                .into_iter()
                .enumerate()
            {
                let (dx, dy) = (qx * 2. - 1., qy * 2. - 1.);
                out.push(Piece::Shard {
                    quarter: (qx, qy),
                    x: cx - half + qx * half + dx * spread * 0.6 * fly,
                    y: cy - half + qy * half + dy * spread * 0.4 * fly + fall,
                    half,
                    side: s,
                    tilt: (index as f32 - 1.5) * 50. * fly,
                    opacity: (1. - p).clamp(0., 1.),
                });
            }
            for index in 0..n {
                let angle = TAU * index as f32 / n as f32 + jitter(index, 6);
                let reach = s * 0.3 + spread * fly * (0.6 + 0.4 * jitter(index, 7).abs());
                out.push(bar(
                    4.,
                    2.,
                    angle + PI * p * 2.,
                    color,
                    1. - p,
                    cx + angle.cos() * reach,
                    cy + angle.sin() * reach + fall,
                ));
            }
        }
    }
    out
}

/// Where the cell `index` of a tile `size` px wide sits, from its centre: a 2 × 2 grid.
pub fn group_cell(index: usize, count: usize, size: f32) -> (f32, f32) {
    let step = size * 0.24;
    let row = index / 2;
    let in_row = if row == count / 2 && count % 2 == 1 {
        1
    } else {
        2
    };
    let column = index % 2;
    let x = if in_row == 1 {
        0.
    } else {
        (column as f32 * 2. - 1.) * step
    };
    let y = if count <= 2 {
        0.
    } else {
        (row as f32 * 2. - 1.) * step
    };
    (x, y)
}

/// The group (its tile shows `count` cells) that is ungrouped at `p` of the animation: the pieces of
/// the preset, from the back to the front.
pub fn ungroup_pieces(
    preset: UngroupAnimation,
    p: f32,
    count: usize,
    vanishing: &Vanishing,
) -> Vec<Piece> {
    let (cx, cy) = vanishing.center;
    let (s, n, spread) = (vanishing.size, vanishing.particles.max(1), vanishing.spread);
    let color = Tint::Effect;
    let mini = s * 0.42;
    let mut out = Vec::new();
    let frame = |scale: f32, alpha: f32| {
        let side = s * scale;
        Piece::Frame {
            x: cx,
            y: cy,
            side,
            radius: s * 0.22,
            border: 2.,
            tint: color,
            alpha,
            fill: alpha * 0.15,
        }
    };
    let cell = |index: usize| group_cell(index, count, s);
    match preset {
        UngroupAnimation::Fade | UngroupAnimation::None => {
            let fade = fade_out(p);
            for index in 0..count {
                let (x, y) = cell(index);
                out.extend(picture(
                    Subject::Cell(index),
                    mini,
                    cx + x,
                    cy + y,
                    1.,
                    0.,
                    1. - fade,
                ));
            }
        }
        UngroupAnimation::Dislock => {
            // The container clicks open, then its icons spring apart with a little twist.
            let open = ease_out(span(p, 0., 0.2));
            let apart = span(p, 0.15, 1.);
            out.push(frame(1. + 0.12 * open, (1. - span(p, 0.15, 0.5)) * 0.9));
            // The click: four short ticks off the corners.
            if p < 0.4 {
                let tick = span(p, 0.05, 0.4);
                for corner in 0..4 {
                    let angle = PI / 4. + PI / 2. * corner as f32;
                    let reach = s * 0.62 + 8. * tick;
                    out.push(bar(
                        7.,
                        2.,
                        angle,
                        color,
                        1. - tick,
                        cx + angle.cos() * reach,
                        cy + angle.sin() * reach,
                    ));
                }
            }
            // An overshoot like a spring, then the icons fade.
            let spring = 1.
                + 1.8 * (1. - (1. - apart).powi(2))
                + 0.25 * (apart * PI * 2.).sin() * (1. - apart);
            for index in 0..count {
                let (x, y) = cell(index);
                let (dx, dy) = if x == 0. && y == 0. {
                    (0., -1.)
                } else {
                    (x, y)
                };
                let length = (dx * dx + dy * dy).sqrt().max(1e-3);
                let push = spread * 0.6 * (spring - 1.);
                out.extend(picture(
                    Subject::Cell(index),
                    mini,
                    cx + x + dx / length * push,
                    cy + y + dy / length * push,
                    1.,
                    (index as f32 - 1.5) * 10. * apart,
                    1. - span(p, 0.55, 1.),
                ));
            }
        }
        UngroupAnimation::Burst => {
            let fly = ease_out(p);
            for index in 0..count {
                let angle = TAU * index as f32 / count.max(1) as f32 - PI / 4.;
                let reach = spread * 1.4 * fly;
                out.extend(picture(
                    Subject::Cell(index),
                    mini,
                    cx + angle.cos() * reach,
                    cy + angle.sin() * reach,
                    1. - 0.4 * fly,
                    0.,
                    1. - p,
                ));
            }
            for index in 0..n {
                let angle = TAU * index as f32 / n as f32 + 0.2;
                let reach = s * 0.3 + spread * fly;
                out.push(dot(
                    2.2 * (1. - p) + 0.8,
                    color,
                    1. - p,
                    cx + angle.cos() * reach,
                    cy + angle.sin() * reach,
                ));
            }
        }
        UngroupAnimation::Zap => {
            let flicker = ((p * 40.).floor() as u32) % 2;
            out.push(frame(
                1.,
                (1. - span(p, 0., 0.3)) * if flicker == 0 { 1. } else { 0.4 },
            ));
            for index in 0..count {
                let (x, y) = cell(index);
                let jolt = 1. + 0.8 * ease_out(span(p, 0.1, 0.6));
                out.extend(picture(
                    Subject::Cell(index),
                    mini,
                    cx + x * jolt,
                    cy + y * jolt,
                    1.,
                    0.,
                    (1. - span(p, 0.4, 1.)) * if flicker == 0 { 1. } else { 0.6 },
                ));
            }
            for index in 0..n {
                let angle = TAU * index as f32 / n as f32 + jitter(index, 8) * 0.4;
                let reach = s * 0.4 + spread * ease_out(span(p, 0., 0.5));
                out.push(bar(
                    spread * 0.3 * (1. - p) + 3.,
                    2.,
                    angle,
                    color,
                    1. - p,
                    cx + angle.cos() * reach,
                    cy + angle.sin() * reach,
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use LaunchAnimation::{Bounce, None as NoLaunch, Orbit, Pulse, Ripple, Rise};

    const ALL: [LaunchAnimation; 5] = [Bounce, Pulse, Rise, Ripple, Orbit];

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn effect() -> Response {
        Response::new(1., 600.)
    }

    fn ring(pose: LaunchPose) -> Ring {
        pose.ring.expect("a ring")
    }

    #[test]
    fn the_reference_is_the_default_duration_and_every_answer_scales_with_the_tempo() {
        assert!(close(tempo(600.), 1.));
        assert!(close(tempo(1_200.), 2.));
        assert!(close(tempo(300.), 0.5));
        assert!(tempo(0.) > 0., "never stands still");
        assert!(close(PRESS_MS / REFERENCE_MS, 0.25));
        assert!(close(DEFLATE_MS / REFERENCE_MS, 0.6));
        let slow = Response::new(1., 1_200.);
        assert!(close(slow.press_ms(), 300.));
        assert!(close(slow.deflate_ms(), 720.));
        assert!(close(slow.cycle_ms(Bounce), 1_200.));
        assert!(close(slow.cycle_ms(Rise), 2_400.));
        assert!(close(slow.cycle_ms(Ripple), 2_200.));
        assert!(close(slow.cycle_ms(Orbit), 2_400.));
        assert!(close(effect().cycle_ms(Pulse), 600.));
    }

    #[test]
    fn a_bounce_hops_ten_pixels_and_a_pulse_swells_ten_with_its_halo() {
        let top = effect().launch(Bounce, 300.);
        assert!(close(top.lift, 10.));
        assert_eq!((top.grow, top.glow, top.ring), (0., 0., None));
        // Fast up, slow at the top: a quarter of the way in, three quarters of the height.
        assert!(close(effect().launch(Bounce, 150.).lift, 7.5));

        let full = effect().launch(Pulse, 300.);
        assert_eq!((full.lift, full.ring), (0., None));
        assert!(close(full.grow, 10.) && close(full.glow, 1.));
        assert!(close(effect().launch(Pulse, 150.).glow, 0.5));
    }

    #[test]
    fn the_cyclic_presets_start_and_end_every_cycle_at_rest() {
        for preset in [Bounce, Pulse] {
            for cycle in 0..3 {
                let at = effect().cycle_ms(preset) * cycle as f32;
                let pose = effect().launch(preset, at);
                assert!(pose.at_rest() || pose.glow == 0., "{preset:?}");
                assert!(
                    pose.lift.abs() < 1e-3 && pose.grow.abs() < 1e-3,
                    "{preset:?}"
                );
            }
        }
        // A Ripple restarts its ring at the outline, at 70 %; an Orbit comes round to the top.
        let ripple = ring(effect().launch(Ripple, 1_100.));
        assert!(close(ripple.outset, 0.) && close(ripple.opacity, 0.7));
        let orbit = ring(effect().launch(Orbit, 1_200.));
        assert!(close(orbit.head, 0.));
    }

    #[test]
    fn every_preset_repeats_exactly_every_cycle_once_it_is_under_way() {
        for preset in ALL {
            let cycle = effect().cycle_ms(preset);
            // Past the rise of a Rise and the fade-in of an Orbit.
            for at in [400., 777., 1_030.] {
                let (first, again) = (
                    effect().launch(preset, at),
                    effect().launch(preset, at + 3. * cycle),
                );
                assert!(close(first.lift, again.lift), "{preset:?} {at}");
                assert!(close(first.grow, again.grow), "{preset:?} {at}");
                assert!(close(first.glow, again.glow), "{preset:?} {at}");
                assert_eq!(first.ring.is_some(), again.ring.is_some());
                if let (Some(a), Some(b)) = (first.ring, again.ring) {
                    assert!(close(a.outset, b.outset) && close(a.opacity, b.opacity));
                    assert!(close(a.head, b.head), "{preset:?} {at}");
                }
            }
        }
    }

    #[test]
    fn a_rise_climbs_five_pixels_once_then_breathes_two_about_them() {
        let rise = effect().rise_ms();
        assert!(close(rise, 300.), "a quarter of the 1.2 s cycle");
        assert_eq!(effect().launch(Rise, 0.).lift, 0.);
        assert!(close(effect().launch(Rise, rise).lift, 5.));
        // Ease-out: more than half of the way after a third of the rise.
        assert!(effect().launch(Rise, rise / 3.).lift > 2.5);
        // Never back to rest while it waits, and never above 7 px.
        let mut previous = 0.;
        for step in 0..=60 {
            let lift = effect().launch(Rise, step as f32 * 5.).lift;
            assert!(lift >= previous - 1e-4, "monotonic while it climbs");
            previous = lift;
        }
        let (mut low, mut high) = (f32::MAX, 0_f32);
        for step in 0..=480 {
            let lift = effect().launch(Rise, rise + step as f32 * 5.).lift;
            low = low.min(lift);
            high = high.max(lift);
        }
        assert!(close(low, 5.) && close(high, 7.), "{low} {high}");
        assert!(
            close(effect().launch(Rise, rise + 600.).lift, 7.),
            "the breath peaks mid-cycle"
        );
        // Nothing but the lift.
        let pose = effect().launch(Rise, 700.);
        assert_eq!((pose.grow, pose.glow, pose.ring), (0., 0., None));
    }

    #[test]
    fn a_ripple_sends_a_ring_out_that_spreads_and_fades_while_the_icon_stays() {
        let start = ring(effect().launch(Ripple, 0.));
        assert!(close(start.outset, 0.) && close(start.opacity, 0.7));
        assert!(close(start.thickness, 1.5) && start.closed());
        // The eight pixels of 0.8 unit, reached at the end of the cycle, ease-out on the way.
        let end = ring(effect().launch(Ripple, 1_099.9));
        assert!(close(end.outset, 8.) && end.opacity < 0.001, "{end:?}");
        let mid = ring(effect().launch(Ripple, 550.));
        assert!(
            mid.outset > 4.,
            "ease-out: past half of the way at half time"
        );
        assert!(close(mid.opacity, 0.7 * 0.25), "quadratic fade");
        assert!(
            mid.thickness > 1.5 && mid.thickness < 2.5,
            "thickens a little"
        );
        // Monotonic within a ring.
        let mut previous = ring(effect().launch(Ripple, 0.));
        for step in 1..110 {
            let now = ring(effect().launch(Ripple, step as f32 * 10.));
            assert!(now.outset >= previous.outset - 1e-4);
            assert!(now.opacity <= previous.opacity + 1e-4);
            previous = now;
        }
        let pose = effect().launch(Ripple, 400.);
        assert_eq!((pose.lift, pose.grow, pose.glow), (0., 0., 0.));
    }

    #[test]
    fn an_orbit_turns_an_arc_at_a_constant_speed_that_fades_in() {
        let early = ring(effect().launch(Orbit, 0.));
        assert!(close(early.opacity, 0.), "fades in");
        let full = ring(effect().launch(Orbit, 300.));
        assert!(close(full.opacity, 0.9));
        assert!(
            close(full.thickness, 2.) && close(full.outset, 2.),
            "2 px, hugging the outline"
        );
        assert!(
            close(full.sweep, 90.) && !full.closed(),
            "a quarter of the outline"
        );
        // 360 degrees of outline per 1.2 s: 90 after 300 ms, whatever the time.
        for (at, head) in [(300., 90.), (600., 180.), (900., 270.), (1_500., 90.)] {
            assert!(
                close(effect().launch(Orbit, at).ring.unwrap().head, head),
                "{at}"
            );
        }
        let (a, b, c) = (
            ring(effect().launch(Orbit, 200.)).head,
            ring(effect().launch(Orbit, 300.)).head,
            ring(effect().launch(Orbit, 400.)).head,
        );
        assert!(close(b - a, c - b), "a constant speed");
        let pose = effect().launch(Orbit, 400.);
        assert_eq!((pose.lift, pose.grow, pose.glow), (0., 0., 0.));
    }

    #[test]
    fn the_intensity_scales_the_amplitude_of_every_preset() {
        let strong = Response::new(1.5, 600.);
        assert!(close(strong.launch(Bounce, 300.).lift, 15.));
        assert!(close(strong.launch(Pulse, 300.).grow, 15.));
        assert!(close(strong.launch(Rise, strong.rise_ms()).lift, 7.5));
        let top = Response::new(1.5, 600.).within(RING_REACH);
        assert!(
            close(ring(top.launch(Ripple, 1_099.9)).outset, 9.),
            "12 px, held to 9"
        );
        assert!(close(
            Response::new(0.5, 600.).launch(Bounce, 300.).lift,
            5.
        ));
        let ripple = ring(Response::new(0.5, 600.).launch(Ripple, 1_099.9));
        assert!(close(ripple.outset, 4.), "0.8 unit at half intensity");
        // The arc of an Orbit is a quarter of the outline at intensity 1, between 45 and 180.
        let sweep = |intensity: f32| ring(Response::new(intensity, 600.).launch(Orbit, 500.)).sweep;
        assert!(close(sweep(0.5), 45.) && close(sweep(1.), 90.) && close(sweep(2.), 180.));
        assert!(close(sweep(0.), 45.) && close(sweep(9.), 180.), "bounded");
        assert!(close(Response::new(0., 600.).launch(Bounce, 300.).lift, 0.));
        assert!(close(
            Response::new(-1., 600.).launch(Bounce, 300.).lift,
            0.
        ));
    }

    #[test]
    fn the_duration_stretches_the_time_of_every_preset_and_not_its_amplitude() {
        let slow = Response::new(1., 1_200.);
        for preset in ALL {
            for share in [0.1, 0.37, 0.8] {
                let (fast_at, slow_at) = (share * 1_200. * 1.7, share * 1_200. * 1.7 * 2.);
                let (a, b) = (
                    effect().launch(preset, fast_at),
                    slow.launch(preset, slow_at),
                );
                assert!(close(a.lift, b.lift), "{preset:?} {share}");
                assert!(close(a.grow, b.grow), "{preset:?} {share}");
                assert!(close(a.glow, b.glow), "{preset:?} {share}");
                if let (Some(a), Some(b)) = (a.ring, b.ring) {
                    assert!(close(a.outset, b.outset), "{preset:?} {share}");
                    assert!(close(a.sweep, b.sweep));
                    // Only the fade-in of an Orbit keeps its own time.
                    if preset == Ripple {
                        assert!(close(a.opacity, b.opacity));
                    }
                }
            }
        }
        // The fade-in of an Orbit and the landing are reactions: they keep their 120 ms.
        assert!(close(ring(slow.launch(Orbit, 120.)).opacity, 0.9));
        assert!(
            slow.launch_frame(Bounce, 1_000. + 119., Some(1_000.))
                .is_some()
                && slow
                    .launch_frame(Bounce, 1_000. + 120., Some(1_000.))
                    .is_none()
        );
    }

    #[test]
    fn a_ring_never_goes_beyond_the_room_it_has_around_the_icon() {
        for room in [0., 0.5, 1.5, 4., 6., 9., 40.] {
            for intensity in [0.5, 1., 2.] {
                let response = Response::new(intensity, 600.).within(room);
                for step in 0..300 {
                    let at = step as f32 * 11.;
                    for preset in [Ripple, Orbit] {
                        if let Some(ring) = response.launch(preset, at).ring {
                            assert!(
                                ring.outset <= room.min(RING_REACH) + 1e-4,
                                "{preset:?} {room}"
                            );
                            assert!(ring.outset >= 0. && ring.thickness > 0.);
                            assert!((0. ..=1.).contains(&ring.opacity), "{ring:?}");
                            assert!((0. ..360.).contains(&ring.head), "{ring:?}");
                        } else {
                            assert!(
                                room <= 0.,
                                "{preset:?} {room}: a ring is drawn when there is room"
                            );
                        }
                    }
                }
            }
        }
        // A ripple in a 3 px room spreads to 3, an orbit thinner than 1.5 px when it has less.
        assert!(close(
            ring(Response::new(1., 600.).within(3.).launch(Ripple, 1_099.9)).outset,
            3.
        ));
        assert!(close(
            ring(Response::new(1., 600.).within(1.).launch(Orbit, 500.)).thickness,
            1.
        ));
        assert!(close(Response::new(1., 600.).within(99.).room, RING_REACH));
        assert!(close(Response::new(1., 600.).within(-4.).room, 0.));
    }

    #[test]
    fn no_pose_goes_out_of_its_bounds() {
        for preset in ALL {
            for intensity in [0.5, 1., 2.] {
                let response = Response::new(intensity, 600.);
                for step in 0..400 {
                    let pose = response.launch(preset, step as f32 * 9.7);
                    assert!(
                        pose.lift >= 0. && pose.lift <= 10. * intensity + 1e-3,
                        "{preset:?}"
                    );
                    assert!(pose.grow >= 0. && pose.grow <= 10. * intensity + 1e-3);
                    assert!((0. ..=1.).contains(&pose.glow));
                }
            }
        }
        assert!(effect().launch(NoLaunch, 123.).at_rest());
        assert!(
            effect().launch(Bounce, -50.).at_rest(),
            "before the start: at rest"
        );
    }

    #[test]
    fn the_icon_settles_in_120_ms_from_the_pose_it_had_whatever_the_preset_and_the_phase() {
        for preset in ALL {
            for end in [0., 37., 150., 299., 300., 451., 600., 1_234., 5_000.] {
                let before = effect().launch(preset, end);
                let start = effect().launch_frame(preset, end, Some(end)).unwrap();
                assert_eq!(
                    start, before,
                    "{preset:?} {end}: it starts from the current pose"
                );
                // Monotonic toward rest, and exactly rest at 120 ms.
                let mut previous = (before.lift, before.grow, before.glow);
                for step in 1..12 {
                    let pose = effect()
                        .launch_frame(preset, end + step as f32 * 10., Some(end))
                        .expect("still settling");
                    assert!(pose.lift <= previous.0 + 1e-4, "{preset:?}");
                    assert!(pose.grow <= previous.1 + 1e-4 && pose.glow <= previous.2 + 1e-4);
                    previous = (pose.lift, pose.grow, pose.glow);
                }
                assert!(
                    effect()
                        .launch_frame(preset, end + 120., Some(end))
                        .is_none()
                );
                assert!(
                    effect()
                        .launch_frame(preset, end + 5_000., Some(end))
                        .is_none()
                );
            }
        }
        // Halfway through, the cubic ease-out has done seven eighths of the way.
        let top = effect().launch(Bounce, 300.).lift;
        let half = effect().launch_frame(Bounce, 360., Some(300.)).unwrap();
        assert!(close(half.lift, top * 0.125));
        // The ring of a Ripple fades out where it was.
        let before = ring(effect().launch(Ripple, 500.));
        let after = ring(effect().launch_frame(Ripple, 560., Some(500.)).unwrap());
        assert!(close(after.outset, before.outset) && close(after.head, before.head));
        assert!(close(after.opacity, before.opacity * 0.125));
        // The pose of rest lasts nothing: a launch ended at once draws its first frame at rest.
        let first = effect().launch_frame(Rise, 0., Some(0.)).unwrap();
        assert!(first.at_rest());
    }

    #[test]
    fn a_launch_that_waits_plays_until_it_is_told_to_end_and_none_draws_nothing() {
        for preset in ALL {
            assert!(effect().launch_frame(preset, 9_999., None).is_some());
            assert_eq!(
                effect().launch_frame(preset, 700., Some(1_000.)),
                Some(effect().launch(preset, 700.)),
                "before its end it is the waiting pose"
            );
        }
        assert!(effect().launch_frame(NoLaunch, 100., None).is_none());
        assert!(effect().launch_frame(NoLaunch, 100., Some(50.)).is_none());
        assert_eq!(Response::launch_over_ms(1_000.), 1_120.);
        assert_eq!(effect().one_shot_ms(NoLaunch), 0.);
        assert!(close(effect().one_shot_ms(Bounce), 600.));
        assert!(close(effect().one_shot_ms(Rise), 300. + 1_200.));
        assert!(close(Response::new(1., 1_200.).one_shot_ms(Orbit), 2_400.));
    }

    #[test]
    fn a_launch_answered_early_plays_two_cycles_at_least_whatever_the_preset() {
        // At the default duration: 600 ms (Bounce, Pulse), 1 100 ms (Ripple), 1 200 ms (Orbit).
        for preset in [Bounce, Pulse, Ripple, Orbit] {
            let cycle = effect().cycle_ms(preset);
            for answered in [0., 100., cycle / 2., cycle, 1.5 * cycle, 2. * cycle] {
                assert!(
                    close(effect().launch_end_ms(preset, answered), 2. * cycle),
                    "{preset:?} answered at {answered}"
                );
            }
        }
        assert_eq!(MIN_LAUNCH_CYCLES, 2);
        assert!(close(effect().launch_end_ms(Bounce, 100.), 1_200.));
    }

    #[test]
    fn a_launch_answered_late_finishes_the_cycle_under_way() {
        // In the middle of the third 600 ms hop: the end of the third.
        assert!(close(effect().launch_end_ms(Bounce, 1_500.), 1_800.));
        assert!(close(effect().launch_end_ms(Pulse, 1_201.), 1_800.));
        assert!(close(effect().launch_end_ms(Bounce, 1_799.), 1_800.));
        // Right at the end of a cycle, nothing is added; a hair past it, a whole cycle is.
        assert!(close(effect().launch_end_ms(Bounce, 1_800.), 1_800.));
        assert!(close(effect().launch_end_ms(Bounce, 1_805.), 2_400.));
        assert!(close(effect().launch_end_ms(Ripple, 2_500.), 3_300.));
        assert!(close(effect().launch_end_ms(Orbit, 2_500.), 3_600.));
        // The end is never before the answer (but for the thousandth of a cycle that counts as
        // the end of one), nor more than a cycle after it.
        for preset in [Bounce, Pulse, Rise, Ripple, Orbit] {
            let cycle = effect().cycle_ms(preset);
            for step in 0..400 {
                let answered = step as f32 * 37.;
                let end = effect().launch_end_ms(preset, answered);
                assert!(
                    end >= answered - cycle * 1e-3 - 1e-2,
                    "{preset:?} {answered}"
                );
                assert!(
                    end <= answered.max(2. * cycle + effect().rise_ms()) + cycle,
                    "{preset:?} {answered}: {end}"
                );
            }
        }
        // Slower duration, slower cycles.
        assert!(close(
            Response::new(1., 1_200.).launch_end_ms(Bounce, 1_500.),
            2_400.
        ));
    }

    #[test]
    fn a_rise_counts_its_cycles_after_its_rise() {
        let rise = effect().rise_ms();
        assert!(close(rise, 300.));
        // Two breaths after the rise, whenever the window shows up before.
        for answered in [0., 100., rise, 1_000., rise + 2_400.] {
            assert!(
                close(effect().launch_end_ms(Rise, answered), rise + 2_400.),
                "answered at {answered}"
            );
        }
        // After them, the end of the cycle under way (1 200 ms from the end of the rise).
        assert!(close(effect().launch_end_ms(Rise, 2_800.), rise + 3_600.));
        assert!(close(effect().launch_end_ms(Rise, 4_000.), rise + 4_800.));
        // The pose at the end of the cycle is the risen height, then the icon settles from there.
        let end = effect().launch_end_ms(Rise, 100.);
        let risen = effect().launch_frame(Rise, end, Some(end)).unwrap();
        assert!(close(risen.lift, 5.));
        let half = effect().launch_frame(Rise, end + 60., Some(end)).unwrap();
        assert!(close(half.lift, 5. * 0.125));
        assert!(effect().launch_frame(Rise, end + 120., Some(end)).is_none());
    }

    #[test]
    fn a_launch_answered_at_the_timeout_is_rounded_up_to_the_end_of_its_cycle() {
        // A 10 s timeout falls in the 17th Bounce hop, which ends it.
        assert!(close(effect().launch_end_ms(Bounce, 10_000.), 10_200.));
        // And a Ripple ring that is out and gone at its end does not start again before landing.
        let end = effect().launch_end_ms(Ripple, 10_000.);
        assert!(close(end, 11_000.), "{end}");
        let at = effect().launch_frame(Ripple, end, Some(end)).unwrap();
        assert!(at.ring.is_none_or(|ring| ring.opacity < 0.01), "{at:?}");
    }

    #[test]
    fn none_ends_when_it_is_answered_and_draws_nothing() {
        assert_eq!(effect().launch_end_ms(NoLaunch, 0.), 0.);
        assert_eq!(effect().launch_end_ms(NoLaunch, 1_234.), 1_234.);
        assert!(effect().launch_frame(NoLaunch, 100., Some(100.)).is_none());
    }

    #[test]
    fn the_outline_runs_clockwise_from_the_middle_of_the_top_edge_at_a_constant_speed() {
        // A 32 px square with 8 px corners.
        let at = |turn: f32| outline_point(32., 8., turn);
        let near = |a: (f32, f32), b: (f32, f32)| close(a.0, b.0) && close(a.1, b.1);
        assert!(near(at(0.), (16., 0.)));
        assert!(near(at(0.25), (32., 16.)), "{:?}", at(0.25));
        assert!(near(at(0.5), (16., 32.)));
        assert!(near(at(0.75), (0., 16.)));
        assert!(
            near(at(1.), (16., 0.)) && near(at(-0.25), (0., 16.)),
            "modulo one"
        );
        // The points where the corners begin and end.
        let length = outline_length(32., 8.);
        assert!(close(length, 4. * 16. + TAU * 8.));
        assert!(near(at(8. / length), (24., 0.)));
        // The corner is a circle of that radius about (24, 8).
        for step in 0..=10 {
            let turn = (8. + FRAC_PI_2 * 8. * step as f32 / 10.) / length;
            let (x, y) = at(turn);
            assert!(
                close(((x - 24.).powi(2) + (y - 8.).powi(2)).sqrt(), 8.),
                "{step}"
            );
        }
        // A constant step of the turn is a constant step along the outline.
        let step = 0.003;
        let mut last = at(0.);
        for index in 1..333 {
            let next = at(index as f32 * step);
            let gap = ((next.0 - last.0).powi(2) + (next.1 - last.1).powi(2)).sqrt();
            assert!(
                gap <= step * length + 1e-3 && gap >= step * length * 0.95,
                "{index} {gap}"
            );
            last = next;
        }
        // Without a radius it is a square; a radius beyond the half side is a circle.
        assert!(near(outline_point(10., 0., 0.125), (10., 0.)));
        assert!(near(outline_point(10., 0., 0.375), (10., 10.)));
        let (x, y) = outline_point(10., 99., 0.1);
        assert!(close(((x - 5.).powi(2) + (y - 5.).powi(2)).sqrt(), 5.));
    }

    #[test]
    fn the_marks_of_an_arc_hold_the_outline_from_the_head_and_fade_to_the_tail() {
        let arc = Ring {
            outset: 1.5,
            thickness: 1.5,
            opacity: 0.9,
            head: 90.,
            sweep: 90.,
        };
        let marks: Vec<Mark> = arc_marks(arc, 32., 8.).collect();
        // A quarter of the outline of the middle of the stroke, a mark every 0.75 px.
        let length = outline_length(32. + 1.5, 8. + 0.75) / 4.;
        assert_eq!(marks.len(), (length / 0.75).ceil() as usize + 1);
        let head = marks[0];
        // 90 degrees of the outline: the middle of the right edge, 0.75 px outside it.
        assert!(close(head.x, 32.75) && close(head.y, 16.), "{head:?}");
        let tail = marks[marks.len() - 1];
        assert!(close(tail.alpha, 0.), "{tail:?}");
        assert!(
            head.alpha > 0.4 && head.alpha < 0.9,
            "lowered for the overlap: {head:?}"
        );
        // The overlap of two marks (a spacing of half a diameter) adds back up to the opacity.
        assert!(close(1. - (1. - head.alpha).powi(2), 0.9));
        for pair in marks.windows(2) {
            assert!(pair[1].alpha <= pair[0].alpha + 1e-5, "fades to the tail");
        }
        // The first half of the arc behind the head is as opaque as the head; the second half fades.
        let half = (marks.len() - 1) / 2;
        for mark in &marks[..=half] {
            assert!(close(mark.alpha, head.alpha), "{mark:?}");
        }
        assert!(marks[half + 2].alpha < head.alpha - 1e-3);
        let three_quarters = marks[(marks.len() - 1) * 3 / 4];
        assert!(
            three_quarters.alpha < head.alpha * 0.8 && three_quarters.alpha > 0.05,
            "{three_quarters:?}"
        );
        // The tail lies a quarter of the outline behind the head: the middle of the top edge.
        assert!(close(tail.x, 16.) && close(tail.y, -0.75), "{tail:?}");
        // Every mark is on the stroke, never inside the icon nor beyond its outer edge.
        for mark in &marks {
            let outside = |x: f32, y: f32| {
                let (cx, cy) = ((x - 16.).abs() - 8., (y - 16.).abs() - 8.);
                (cx.max(0.).powi(2) + cy.max(0.).powi(2)).sqrt() + cx.max(cy).min(0.) - 8.
            };
            let distance = outside(mark.x, mark.y);
            assert!(distance > 0. && distance < 1.5, "{mark:?} {distance}");
        }
    }

    #[test]
    fn nothing_is_drawn_for_a_closed_empty_or_invisible_ring() {
        let arc = Ring {
            outset: 1.5,
            thickness: 1.5,
            opacity: 0.9,
            head: 0.,
            sweep: 90.,
        };
        assert!(arc_marks(arc, 32., 8.).count() > 0);
        assert_eq!(arc_marks(Ring { sweep: 360., ..arc }, 32., 8.).count(), 0);
        assert_eq!(arc_marks(Ring { sweep: 0., ..arc }, 32., 8.).count(), 0);
        assert_eq!(arc_marks(Ring { opacity: 0., ..arc }, 32., 8.).count(), 0);
        assert_eq!(
            arc_marks(
                Ring {
                    thickness: 0.,
                    ..arc
                },
                32.,
                8.
            )
            .count(),
            0
        );
        // The longer arc has more marks, and the outline of a larger icon needs more.
        let long = arc_marks(Ring { sweep: 180., ..arc }, 32., 8.).count();
        assert!(long > arc_marks(arc, 32., 8.).count());
        assert!(arc_marks(arc, 64., 8.).count() > arc_marks(arc, 32., 8.).count());
    }

    #[test]
    fn the_press_is_the_bounce_parabola_upside_down() {
        assert_eq!(parabola(0.), 0.);
        assert_eq!(parabola(1.), 0.);
        assert!(close(parabola(0.5), 1.));
        assert!(close(parabola(0.25), parabola(0.75)), "symmetric");
        assert_eq!(parabola(-1.), 0., "clamped");

        assert_eq!(effect().press(0.), 0.);
        assert!(
            close(effect().press(75.), 3.),
            "3 px halfway through 150 ms"
        );
        assert_eq!(effect().press(150.), 0., "back at rest");
        assert_eq!(effect().press(900.), 0.);
        assert!(close(Response::new(2., 600.).press(75.), 6.));
        assert!(close(Response::new(0.5, 600.).press(75.), 1.5));
        // Twice the duration: twice as long, the same sink at the same share of it.
        assert!(close(Response::new(1., 1_200.).press(150.), 3.));
        assert_eq!(press_depth(-1.), 0.);
    }

    #[test]
    fn a_deflate_shrinks_sixteen_percent_and_fades_by_forty_eight_then_comes_back() {
        assert_eq!(effect().deflate(0., true), Look::REST);
        let bottom = effect().deflate(180., true);
        assert!(
            close(bottom.scale, 0.84) && close(bottom.opacity, 0.52),
            "{bottom:?}"
        );
        assert_eq!(effect().deflate(900., true), Look::REST);
        // One window among several: half of it.
        let one_of_many = effect().deflate(180., false);
        assert!(close(one_of_many.scale, 0.92) && close(one_of_many.opacity, 0.76));
        // Twice the duration: the same look at the same share of the time.
        assert_eq!(Response::new(1., 1_200.).deflate(360., true), bottom);
        // The opacity never goes below nothing, even at a high intensity.
        assert!(Response::new(9., 600.).deflate(180., true).opacity >= 0.);
        // An icon that leaves goes on to nothing, then its room closes up.
        let gone = effect().leave(180.);
        assert!(close(gone.scale, 0.68) && gone.opacity == 0.);
        assert_eq!(effect().leave(500.), gone);
        assert_eq!(effect().room_left(0.), 1.);
        assert_eq!(effect().room_left(380.), 0.);
        assert!(close(LEAVE_MS, 380.) && close(effect().leave_ms(), 380.));
        assert_eq!(
            Response::new(1., 1_200.).room_left(320.),
            1.,
            "still whole at 160 reference ms"
        );
        assert_eq!(Response::new(1., 1_200.).leave(360.), gone);
    }

    #[test]
    fn the_trail_of_an_arc_is_full_over_its_first_half_then_fades() {
        assert_eq!(trail(0.), 1.);
        assert_eq!(trail(0.5), 1.);
        assert!(close(trail(0.75), 0.5));
        assert!(close(trail(1.), 0.));
        assert_eq!(trail(-1.), 1.);
        assert_eq!(trail(9.), 0.);
    }

    #[test]
    fn a_closed_ring_is_one_outline_and_an_arc_a_chain_of_marks() {
        let ripple = ring(effect().launch(Ripple, 550.));
        match ring_stroke(ripple, 32., 8.) {
            Stroke::Outline {
                left,
                top,
                side,
                radius,
                border,
            } => {
                assert!(close(left, -ripple.outset) && close(top, -ripple.outset));
                assert!(close(side, 32. + 2. * ripple.outset));
                assert!(close(radius, 8. + ripple.outset));
                assert!(close(border, ripple.thickness));
            }
            other => panic!("a Ripple is an outline: {other:?}"),
        }
        let orbit = ring(effect().launch(Orbit, 500.));
        match ring_stroke(orbit, 32., 8.) {
            Stroke::Marks { diameter, marks } => {
                assert!(close(diameter, 2.));
                assert_eq!(marks, arc_marks(orbit, 32., 8.).collect::<Vec<_>>());
            }
            other => panic!("an Orbit is a chain of marks: {other:?}"),
        }
    }

    #[test]
    fn a_ring_has_the_room_of_the_gap_or_of_the_capsule_whichever_is_less() {
        assert_eq!(ring_room(10., 6.), 6.);
        assert_eq!(ring_room(4., 6.), 4.);
        assert_eq!(ring_room(-3., 6.), 0., "a flush Dock leaves none");
        // The Pulse halo blurs 1.5 units: 15 px at intensity 1, in proportion to the intensity.
        assert!(close(effect().halo_blur(), 15.));
        assert!(close(Response::new(2., 600.).halo_blur(), 30.));
        assert!(close(Response::new(0.5, 600.).halo_blur(), 7.5));
        assert_eq!(Response::new(0., 600.).halo_blur(), 0.);
    }

    fn vanishing() -> Vanishing {
        Vanishing {
            center: (100., 80.),
            size: 48.,
            particles: 7,
            spread: 30.,
        }
    }

    const UNPINS: [UnpinAnimation; 7] = [
        UnpinAnimation::Fade,
        UnpinAnimation::Poof,
        UnpinAnimation::Burn,
        UnpinAnimation::Zap,
        UnpinAnimation::Pop,
        UnpinAnimation::Swirl,
        UnpinAnimation::Shatter,
    ];
    const UNGROUPS: [UngroupAnimation; 4] = [
        UngroupAnimation::Dislock,
        UngroupAnimation::Burst,
        UngroupAnimation::Fade,
        UngroupAnimation::Zap,
    ];

    fn pictures(pieces: &[Piece]) -> Vec<(Subject, f32, f32)> {
        pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Picture {
                    subject,
                    scale,
                    opacity,
                    ..
                } => Some((*subject, *scale, *opacity)),
                _ => None,
            })
            .collect()
    }

    fn count(pieces: &[Piece], wanted: fn(&Piece) -> bool) -> usize {
        pieces.iter().filter(|piece| wanted(piece)).count()
    }

    #[test]
    fn the_curves_of_the_unpin_poses_are_the_ones_the_dock_always_used() {
        assert_eq!(ease_in_cubic(0.5), 0.125);
        assert_eq!(ease_in_cubic(-1.), 0.);
        assert_eq!(ease_in_cubic(2.), 1.);
        assert_eq!(ease_out(0.), 0.);
        assert_eq!(ease_out(1.), 1.);
        assert!(ease_out(0.5) > 0.5 && ease_in_cubic(0.5) < 0.5);
        assert_eq!(span(0.5, 0.25, 0.75), 0.5);
        assert_eq!(span(0., 0.25, 0.75), 0.);
        assert_eq!(span(1., 0.25, 0.75), 1.);
        for index in 0..50 {
            assert!((-1. ..=1.).contains(&jitter(index, 3)));
        }
        // A jitter never changes between frames, nor between builds.
        assert!(close(jitter(0, 1), -0.497));
        assert_ne!(jitter(3, 2), jitter(4, 2));
    }

    #[test]
    fn every_unpin_preset_starts_with_the_icon_whole_and_ends_with_nothing_left() {
        for preset in UNPINS {
            let start = unpin_pieces(preset, 0., &vanishing());
            let whole = pictures(&start).iter().any(|(subject, scale, opacity)| {
                *subject == Subject::Icon && close(*scale, 1.) && close(*opacity, 1.)
            });
            let remains = start
                .iter()
                .any(|piece| matches!(piece, Piece::Remains { .. }));
            let shards = count(&start, |piece| matches!(piece, Piece::Shard { .. }));
            // At the release the icon is there, whole: a picture, its remains or its shards.
            assert!(whole || remains || shards == 4, "{preset:?}: {start:?}");
            // At the end no picture is left, whatever the preset.
            let end = unpin_pieces(preset, 1., &vanishing());
            assert!(pictures(&end).is_empty(), "{preset:?}");
            assert!(
                !end.iter()
                    .any(|piece| matches!(piece, Piece::Remains { .. })),
                "{preset:?}"
            );
            for step in 0..=20 {
                for piece in unpin_pieces(preset, step as f32 / 20., &vanishing()) {
                    if let Piece::Picture { opacity, scale, .. } = piece {
                        assert!(
                            opacity > 0.01 && scale > 0.01,
                            "{preset:?}: never invisible"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_unpin_presets_keep_their_shape() {
        let is_dot = |piece: &Piece| matches!(piece, Piece::Dot { .. });
        let is_bar = |piece: &Piece| matches!(piece, Piece::Bar { .. });
        // Poof: the cloud and one puff per particle, the icon popping away over the first third.
        let poof = unpin_pieces(UnpinAnimation::Poof, 0.15, &vanishing());
        assert_eq!(count(&poof, is_dot), 1 + 7);
        let (_, scale, opacity) = pictures(&poof)[0];
        assert!(
            close(opacity, 0.5) && close(scale, 0.75),
            "{scale} {opacity}"
        );
        assert!(pictures(&unpin_pieces(UnpinAnimation::Poof, 0.3, &vanishing())).is_empty());
        // Shatter: four shards that fall and as many splinters as particles.
        let shatter = unpin_pieces(UnpinAnimation::Shatter, 0.5, &vanishing());
        assert_eq!(
            count(&shatter, |piece| matches!(piece, Piece::Shard { .. })),
            4
        );
        assert_eq!(count(&shatter, is_bar), 7);
        // Burn: what is left of the icon shrinks to nothing at 85 % while the embers go on.
        let burning = unpin_pieces(UnpinAnimation::Burn, 0.4, &vanishing());
        let Some(Piece::Remains { height, y, .. }) = burning.first().copied() else {
            panic!("the icon burns from the top: {burning:?}")
        };
        assert!(height > 0.5 && height < 48. && close(y, 80. + 24. - height));
        assert_eq!(count(&burning, is_bar), 2, "the flame front and its glow");
        assert!(
            !unpin_pieces(UnpinAnimation::Burn, 0.9, &vanishing())
                .iter()
                .any(|piece| matches!(piece, Piece::Remains { .. }))
        );
        // Pop: the bubble swells over a third of the time, then a ring and one droplet per particle.
        let swollen = unpin_pieces(UnpinAnimation::Pop, 0.35 - 0.001, &vanishing());
        assert!(pictures(&swollen)[0].1 > 1.29);
        let burst = unpin_pieces(UnpinAnimation::Pop, 0.7, &vanishing());
        assert!(pictures(&burst).is_empty());
        assert_eq!(
            count(&burst, |piece| matches!(piece, Piece::Ring { .. })),
            1
        );
        assert_eq!(count(&burst, is_dot), 7);
        // Zap: the white flash and the shrinking icon, and sparks.
        let zap = unpin_pieces(UnpinAnimation::Zap, 0.1, &vanishing());
        assert!(zap.iter().any(|piece| matches!(
            piece,
            Piece::Dot {
                tint: Tint::White,
                ..
            }
        )));
        // Swirl: the icon spins up to a turn and a half while it goes away.
        let swirl = unpin_pieces(UnpinAnimation::Swirl, 0.99, &vanishing());
        assert!(
            swirl
                .iter()
                .all(|piece| !matches!(piece, Piece::Picture { tilt, .. } if *tilt > 540.))
        );
        // Fade: the icon alone, fading and shrinking by 15 %.
        let fade = unpin_pieces(UnpinAnimation::Fade, 0.5, &vanishing());
        assert_eq!(fade.len(), 1);
        let (_, scale, opacity) = pictures(&fade)[0];
        assert!(close(opacity, 1. - 0.875) && close(scale, 1. - 0.15 * 0.875));
    }

    #[test]
    fn the_cells_of_a_tile_sit_in_a_two_by_two_grid() {
        assert_eq!(group_cell(0, 4, 50.), (-12., -12.));
        assert_eq!(group_cell(3, 4, 50.), (12., 12.));
        // Two icons: side by side on the middle row; three: the last one centred.
        assert_eq!(group_cell(1, 2, 50.), (12., 0.));
        assert_eq!(group_cell(2, 3, 50.), (0., 12.));
    }

    #[test]
    fn every_ungroup_preset_draws_the_cells_of_the_group_and_ends_with_nothing() {
        for preset in UNGROUPS {
            for cells in [1, 2, 3, 4] {
                for step in 0..=10 {
                    for piece in ungroup_pieces(preset, step as f32 / 10., cells, &vanishing()) {
                        if let Piece::Picture { subject, .. } = piece {
                            assert!(
                                matches!(subject, Subject::Cell(index) if index < cells),
                                "{preset:?}"
                            );
                        }
                    }
                }
                let end = ungroup_pieces(preset, 1., cells, &vanishing());
                assert!(pictures(&end).is_empty(), "{preset:?} {cells}");
            }
        }
        // Dislock and Zap show the container; Burst and Fade only its icons.
        let framed = |preset| {
            ungroup_pieces(preset, 0.1, 4, &vanishing())
                .iter()
                .any(|piece| matches!(piece, Piece::Frame { .. }))
        };
        assert!(framed(UngroupAnimation::Dislock) && framed(UngroupAnimation::Zap));
        assert!(!framed(UngroupAnimation::Burst) && !framed(UngroupAnimation::Fade));
        // The four cells of a tile are in their places at the release of a Fade.
        let fade = ungroup_pieces(UngroupAnimation::Fade, 0., 4, &vanishing());
        assert_eq!(pictures(&fade).len(), 4);
        let Piece::Picture { x, y, side, .. } = fade[0] else {
            panic!("a picture")
        };
        let (dx, dy) = group_cell(0, 4, 48.);
        assert!(close(x, 100. + dx) && close(y, 80. + dy) && close(side, 48. * 0.42));
    }

    // -----------------------------------------------------------------------------------------
    // Focus and Close answers, Unpin and Ungroup as situations
    // -----------------------------------------------------------------------------------------

    const FOCUSES: [FocusAnimation; 5] = [
        FocusAnimation::Press,
        FocusAnimation::Pulse,
        FocusAnimation::LightUp,
        FocusAnimation::Lift,
        FocusAnimation::Ripple,
    ];
    const CLOSES: [CloseAnimation; 5] = [
        CloseAnimation::Deflate,
        CloseAnimation::Fade,
        CloseAnimation::Sink,
        CloseAnimation::Dissolve,
        CloseAnimation::ShrinkToDot,
    ];

    /// A pose within the bounds any answer keeps: the icon never grows beyond its place by more than
    /// a few pixels, never turns negative, and a ring stays inside the room it has.
    fn bounded(pose: &Pose, what: &str) {
        assert!((0. ..=1.).contains(&pose.opacity), "{what}: {pose:?}");
        assert!((0. ..=1.5).contains(&pose.scale), "{what}: {pose:?}");
        assert!((0. ..=1.).contains(&pose.veil), "{what}: {pose:?}");
        assert!((0. ..=1.).contains(&pose.round), "{what}: {pose:?}");
        assert!((0. ..=1.).contains(&pose.collapse), "{what}: {pose:?}");
        assert!((0. ..=1.).contains(&pose.dissolved), "{what}: {pose:?}");
        assert!(
            pose.lift.abs() <= 24. && (0. ..=12.).contains(&pose.grow),
            "{what}: {pose:?}"
        );
        if let Some(ring) = pose.ring {
            assert!(
                ring.outset <= RING_REACH && ring.opacity <= 1.,
                "{what}: {pose:?}"
            );
        }
    }

    #[test]
    fn every_answer_to_a_focus_is_over_within_the_slide_of_the_indicator() {
        assert!(close(FOCUS_CAP_MS, 360.));
        for animation in FOCUSES {
            let ms = focus_ms(animation);
            assert!(ms > 0. && ms <= FOCUS_CAP_MS, "{animation:?} {ms}");
            // At the default duration, whatever the intensity.
            for intensity in [0.5, 1., 2.] {
                let response = Response::new(intensity, 600.);
                assert!(close(response.focus_ms(animation), ms), "{animation:?}");
            }
        }
        assert_eq!(focus_ms(FocusAnimation::None), 0.);
        // The fractions of the common duration: ¼, ⅖, ⅓, ≈⅜, ⅗.
        let slow = Response::new(1., 1_200.);
        assert!(close(slow.focus_ms(FocusAnimation::Press), 300.));
        assert!(close(slow.focus_ms(FocusAnimation::Pulse), 480.));
        assert!(close(slow.focus_ms(FocusAnimation::LightUp), 400.));
        assert!(close(slow.focus_ms(FocusAnimation::Lift), 440.));
        assert!(close(slow.focus_ms(FocusAnimation::Ripple), 720.));
    }

    #[test]
    fn a_focus_answer_starts_and_ends_at_rest_and_stays_within_bounds() {
        for animation in FOCUSES {
            for (intensity, duration) in [(0.5, 300.), (1., 600.), (2., 1_500.)] {
                let response = Response::new(intensity, duration);
                let total = response.focus_ms(animation);
                // Before, at the release and after: the icon at rest.
                assert!(response.focus(animation, -50.).at_rest(), "{animation:?}");
                assert!(response.focus(animation, total).at_rest(), "{animation:?}");
                assert!(response.focus(animation, total + 1_000.).at_rest());
                let first = response.focus(animation, 0.);
                let last = response.focus(animation, total - 1e-3);
                for edge in [first, last] {
                    assert!(
                        edge.lift.abs() < 0.01 && edge.grow.abs() < 0.01 && edge.veil < 0.01,
                        "{animation:?} {edge:?}"
                    );
                }
                // A ring is born on the outline of the icon, and is gone at the end.
                assert!(
                    first.ring.is_none_or(|ring| ring.outset < 0.01),
                    "{first:?}"
                );
                assert!(last.ring.is_none_or(|ring| ring.opacity < 0.01), "{last:?}");
                for step in 0..=200 {
                    let pose = response.focus(animation, total * step as f32 / 200.);
                    bounded(&pose, &format!("{animation:?}"));
                }
            }
        }
        assert!(effect().focus(FocusAnimation::None, 75.).at_rest());
    }

    #[test]
    fn a_press_a_pulse_a_light_up_and_a_lift_have_the_amplitudes_of_the_mockup() {
        // Press: 3 px toward the edge halfway (the old Press, now a pose).
        let press = effect().focus(FocusAnimation::Press, 75.);
        assert!(close(press.lift, -3.) && close(press.lift, -effect().press(75.)));
        // Pulse: 30 % of the launch swell, 3 px, and no halo (no channel for it).
        let pulse = effect().focus(FocusAnimation::Pulse, 120.);
        assert!(close(pulse.grow, 3.), "{pulse:?}");
        assert!(pulse.ring.is_none() && pulse.lift == 0. && pulse.veil == 0.);
        assert!(close(
            effect().launch(Pulse, 300.).grow,
            effect().focus(FocusAnimation::Pulse, 120.).grow * 10. / 3.
        ));
        // Light up: a white veil of 22 %, 50 % at the most; nothing moves.
        let light = effect().focus(FocusAnimation::LightUp, 100.);
        assert!(close(light.veil, 0.22), "{light:?}");
        assert!(light.lift == 0. && light.grow == 0. && light.scale == 1.);
        assert!(close(
            Response::new(2., 600.)
                .focus(FocusAnimation::LightUp, 100.)
                .veil,
            0.44
        ));
        assert!(close(
            Response::new(9., 600.)
                .focus(FocusAnimation::LightUp, 100.)
                .veil,
            0.5
        ));
        // Lift: up 4 px at 35 % of the time, fast up, slow down.
        let top = effect().focus(FocusAnimation::Lift, 0.35 * 220.);
        assert!(close(top.lift, 4.), "{top:?}");
        let mut last = 0.;
        for step in 0..=77 {
            let lift = effect().focus(FocusAnimation::Lift, step as f32 * 1.).lift;
            assert!(lift >= last - 1e-4, "rises until 35 %");
            last = lift;
        }
        for step in 78..220 {
            let lift = effect().focus(FocusAnimation::Lift, step as f32).lift;
            assert!(lift <= last + 1e-4, "settles after it");
            last = lift;
        }
        assert!(
            effect().focus(FocusAnimation::Lift, 220. * 0.1).lift > 4. * 0.5,
            "ease-out: past half of the way at a third of the rise"
        );
    }

    #[test]
    fn a_focus_ripple_sends_one_ring_held_by_the_room_it_has() {
        let start = effect()
            .focus(FocusAnimation::Ripple, 0.)
            .ring
            .expect("a ring");
        assert!(close(start.outset, 0.) && close(start.opacity, 0.7) && start.closed());
        let mid = effect()
            .focus(FocusAnimation::Ripple, 180.)
            .ring
            .expect("a ring");
        assert!(mid.outset > 3., "ease-out cubic: past half of 6 px");
        let end = effect()
            .focus(FocusAnimation::Ripple, 359.9)
            .ring
            .expect("a ring");
        assert!(close(end.outset, 6.) && end.opacity < 0.001, "{end:?}");
        // The icon does not move.
        let pose = effect().focus(FocusAnimation::Ripple, 100.);
        assert!(pose.lift == 0. && pose.grow == 0. && pose.scale == 1. && pose.opacity == 1.);
        // In a tight Dock the ring is as far as the room goes; in a flush one it is not drawn.
        let tight = effect().within(2.).focus(FocusAnimation::Ripple, 359.9);
        assert!(close(tight.ring.unwrap().outset, 2.));
        assert!(
            effect()
                .within(0.)
                .focus(FocusAnimation::Ripple, 100.)
                .ring
                .is_none()
        );
        // The very ring of a launch Ripple, at 60 % of its reach.
        let launch = effect().launch(Ripple, 550.).ring.unwrap();
        let focus = effect().focus(FocusAnimation::Ripple, 180.).ring.unwrap();
        assert!(close(launch.outset / focus.outset, 8. / 6.));
        assert!(close(launch.opacity, focus.opacity));
    }

    #[test]
    fn every_close_answer_goes_and_comes_back_to_rest_within_bounds() {
        for animation in CLOSES {
            for (intensity, duration) in [(0.5, 300.), (1., 600.), (2., 1_500.)] {
                let response = Response::new(intensity, duration);
                let total = response.close_ms(animation);
                assert!(total > 0., "{animation:?}");
                for last in [true, false] {
                    assert!(response.close(animation, -10., last).at_rest());
                    assert!(response.close(animation, total, last).at_rest());
                    assert!(response.close(animation, total + 900., last).at_rest());
                    let edge = response.close(animation, 0., last);
                    assert!(
                        edge.lift.abs() < 0.01
                            && (edge.opacity - 1.).abs() < 0.01
                            && (edge.scale - 1.).abs() < 0.01
                            && edge.dissolved < 0.01,
                        "{animation:?} {edge:?}"
                    );
                    for step in 0..=200 {
                        let pose = response.close(animation, total * step as f32 / 200., last);
                        bounded(&pose, &format!("{animation:?} {intensity}"));
                    }
                }
            }
        }
        assert!(effect().close(CloseAnimation::None, 100., true).at_rest());
        assert_eq!(close_ms(CloseAnimation::None), 0.);
        // Far past the range of the parameter, opacity and size never turn negative or exceed the rest.
        for animation in CLOSES {
            for step in 0..=50 {
                let at = close_ms(animation) * step as f32 / 50.;
                let pose = Response::new(9., 600.).close(animation, at, true);
                assert!((0. ..=1.).contains(&pose.opacity), "{animation:?} {pose:?}");
                assert!((0. ..=1.).contains(&pose.scale), "{animation:?} {pose:?}");
                assert!(
                    (0. ..=1.).contains(&pose.dissolved),
                    "{animation:?} {pose:?}"
                );
            }
        }
    }

    #[test]
    fn the_close_answers_have_the_durations_and_depths_of_the_mockup() {
        // Reference milliseconds: Deflate ⅗, Fade ½, Sink ⅗, Dissolve 0.7, Shrink to dot ≈ 0.63.
        assert!(close(close_ms(CloseAnimation::Deflate), 360.));
        assert!(close(close_ms(CloseAnimation::Fade), 300.));
        assert!(close(close_ms(CloseAnimation::Sink), 360.));
        assert!(close(close_ms(CloseAnimation::Dissolve), 420.));
        assert!(close(close_ms(CloseAnimation::ShrinkToDot), 380.));
        // Fade: 45 % of the opacity at the bottom, the size untouched.
        let fade = effect().close(CloseAnimation::Fade, 150., true);
        assert!(
            close(fade.opacity, 0.55) && fade.scale == 1. && fade.lift == 0.,
            "{fade:?}"
        );
        // Sink: 7 px toward the edge and 40 % of the opacity at the bottom.
        let sink = effect().close(CloseAnimation::Sink, 180., true);
        assert!(
            close(sink.lift, -7.) && close(sink.opacity, 0.6),
            "{sink:?}"
        );
        // Dissolve: 70 % of the tiles at the bottom.
        let dissolve = effect().close(CloseAnimation::Dissolve, 210., true);
        assert!(close(dissolve.dissolved, 0.7), "{dissolve:?}");
        // Shrink to dot: 80 % smaller, round, the colour of the dot and the dot's place, at 55 %.
        let dot = effect().close(CloseAnimation::ShrinkToDot, 0.55 * 380., true);
        assert!(close(dot.scale, 0.2) && close(dot.collapse, 1.), "{dot:?}");
        assert!(close(dot.lift, -18.) && close(dot.opacity, 0.75), "{dot:?}");
        assert!(dot.round > 0.99);
        // Down slower than back: the bottom is reached at 55 % of the time.
        let before = effect().close(CloseAnimation::ShrinkToDot, 0.4 * 380., true);
        let after = effect().close(CloseAnimation::ShrinkToDot, 0.7 * 380., true);
        assert!(before.scale > dot.scale && after.scale > dot.scale);
    }

    #[test]
    fn a_window_among_several_plays_every_close_answer_at_half_strength() {
        for animation in CLOSES {
            let bottom = |last: bool| {
                (0..=100)
                    .map(|step| {
                        effect().close(animation, close_ms(animation) * step as f32 / 100., last)
                    })
                    .fold(Pose::REST, |worst, pose| Pose {
                        lift: worst.lift.min(pose.lift),
                        scale: worst.scale.min(pose.scale),
                        opacity: worst.opacity.min(pose.opacity),
                        dissolved: worst.dissolved.max(pose.dissolved),
                        collapse: worst.collapse.max(pose.collapse),
                        ..worst
                    })
            };
            let (whole, half) = (bottom(true), bottom(false));
            let depth = |pose: Pose| {
                (1. - pose.opacity) + (1. - pose.scale) + pose.lift.abs() / 10. + pose.dissolved
            };
            assert!(depth(whole) > 0.1, "{animation:?}");
            // Shrink to dot is held by its bounds (80 % of the size, capped at 88 %): half of 0.8 is
            // 0.4; the others scale linearly.
            assert!(
                close(depth(half) * 2., depth(whole)) || animation == CloseAnimation::ShrinkToDot,
                "{animation:?}: {whole:?} vs {half:?}"
            );
        }
        assert!(close(
            effect().close(CloseAnimation::Fade, 150., false).opacity,
            0.775
        ));
        assert!(close(
            effect().close(CloseAnimation::Sink, 180., false).lift,
            -3.5
        ));
    }

    #[test]
    fn the_icon_that_leaves_goes_on_a_leg_of_its_own_to_nothing() {
        let legs = [
            (CloseAnimation::Deflate, 180.),
            (CloseAnimation::Fade, 180.),
            (CloseAnimation::Sink, 220.),
            (CloseAnimation::Dissolve, 300.),
            (CloseAnimation::ShrinkToDot, 260.),
        ];
        for (animation, leg) in legs {
            assert!(close(leave_leg_ms(animation), leg), "{animation:?}");
            assert!(close(effect().leave_ms_of(animation), leg - 20. + 220.));
            // It starts whole, and it is gone at the end of the leg, for good.
            assert!(
                effect().leave_pose(animation, 0.).at_rest(),
                "{animation:?}"
            );
            assert!(effect().leave_pose(animation, leg).gone(), "{animation:?}");
            assert!(
                effect().leave_pose(animation, leg + 500.).gone(),
                "{animation:?}"
            );
            // Never on the way back: what is lost never comes back.
            let mut previous = 1.;
            for step in 0..=100 {
                let pose = effect().leave_pose(animation, leg * step as f32 / 100.);
                bounded(&pose, &format!("leave {animation:?}"));
                let left = pose.opacity * pose.scale * (1. - pose.dissolved);
                assert!(left <= previous + 1e-4, "{animation:?} at {step}");
                previous = left;
            }
            // The neighbours close up the room in 220 ms, 20 ms before the icon has gone.
            assert_eq!(effect().room_left_of(animation, 0.), 1.);
            assert_eq!(effect().room_left_of(animation, leg - 20.), 1.);
            assert!(effect().room_left_of(animation, leg + 100.) < 1.);
            assert_eq!(effect().room_left_of(animation, leg + 200.), 0.);
        }
        // Deflate: the same leg and room as ever.
        assert!(close(
            effect().leave_ms_of(CloseAnimation::Deflate),
            LEAVE_MS
        ));
        assert_eq!(
            effect().leave_pose(CloseAnimation::Deflate, 90.),
            effect().leave(90.).into()
        );
        assert_eq!(
            effect().room_left_of(CloseAnimation::Deflate, 300.),
            effect().room_left(300.)
        );
        // Each animation's own way out: Sink goes down, Dissolve loses its tiles, the dot is round.
        assert!(effect().leave_pose(CloseAnimation::Sink, 110.).lift < -4.);
        assert!(
            effect()
                .leave_pose(CloseAnimation::Dissolve, 200.)
                .dissolved
                > 0.3
        );
        let dot = effect().leave_pose(CloseAnimation::ShrinkToDot, 200.);
        assert!(
            dot.collapse > 0.7 && dot.round > 0.5 && dot.scale < 0.5,
            "{dot:?}"
        );
        // The slower the duration, the longer the leg (tempo).
        assert!(close(
            Response::new(1., 1_200.).leave_ms_of(CloseAnimation::Sink),
            2. * (220. - 20. + 220.)
        ));
        // Louder at a high intensity, but never more than 20 px.
        assert!(close(
            Response::new(9., 600.)
                .leave_pose(CloseAnimation::Sink, 220.)
                .lift,
            -20.
        ));
    }

    #[test]
    fn the_tiles_of_a_dissolve_go_one_after_the_other_in_a_fixed_order() {
        let tiles = DISSOLVE_GRID * DISSOLVE_GRID;
        assert_eq!(tiles, 16);
        // Whole at rest, nothing left once dissolved.
        for index in 0..tiles {
            let whole = dissolve_tile(0., index, 32.);
            assert!(
                close(whole.alpha, 1.) && whole.dx == 0. && whole.dy == 0.,
                "{index}"
            );
            assert!(dissolve_tile(1., index, 32.).alpha < 0.001, "{index}");
        }
        // Thresholds are a permutation: a different tile goes at each sixteenth.
        let mut order: Vec<usize> = (0..tiles).collect();
        order.sort_by(|a, b| {
            dissolve_threshold(*a)
                .partial_cmp(&dissolve_threshold(*b))
                .unwrap()
        });
        let mut seen = order.clone();
        seen.dedup();
        assert_eq!(seen.len(), tiles);
        let mut tenth = 0;
        for step in 0..=20 {
            let cover = step as f32 / 20.;
            let alive = (0..tiles)
                .filter(|index| dissolve_tile(cover, *index, 32.).alpha > 0.5)
                .count();
            assert!(alive <= tiles - tenth.min(tiles), "monotonic: {alive}");
            tenth = tiles - alive;
        }
        // A tile that fades drifts outward and a little up (y runs down).
        let far = dissolve_tile(0.5, 0, 32.);
        assert!(far.alpha < 1. && far.dx <= 0. && far.dy < 0., "{far:?}");
        let drift = dissolve_tile(0.5, 15, 32.);
        assert!(drift.dx >= 0., "{drift:?}");
        // Twice the icon, twice the drift.
        let big = dissolve_tile(0.5, 0, 64.);
        assert!(
            close(big.dy, far.dy * 2.) || big.dy.abs() > far.dy.abs(),
            "{big:?}"
        );
    }

    #[test]
    fn two_answers_at_once_add_up_without_leaving_the_bounds() {
        let press = effect().focus(FocusAnimation::Press, 75.);
        let deflate = effect().close(CloseAnimation::Deflate, 180., true);
        let both = press.with(deflate);
        assert!(close(both.lift, -3.) && close(both.scale, 0.84) && close(both.opacity, 0.52));
        assert_eq!(Pose::REST.with(Pose::REST), Pose::REST);
        assert!(Pose::REST.at_rest() && !press.at_rest());
        assert_eq!(Pose::default(), Pose::REST);
    }

    #[test]
    fn unpin_and_ungroup_last_a_share_of_the_common_duration_and_the_intensity_widens_the_spread() {
        // 520 ms at 600: the length the Effect gloof-dock-unpin always played.
        assert!(close(effect().unpin_ms(), 520.));
        assert!(close(UNPIN_MS / REFERENCE_MS, 520. / 600.));
        assert!(close(Response::new(1., 1_200.).unpin_ms(), 1_040.));
        assert!(close(Response::new(1., 300.).unpin_ms(), 260.));
        // Intensity multiplies the spread, the particles are left as they are.
        let at = |intensity: f32| Response::new(intensity, 600.).vanishing((10., 20.), 32., 9, 30.);
        assert!(
            close(at(1.).spread, 30.) && close(at(2.).spread, 60.) && close(at(0.5).spread, 15.)
        );
        assert_eq!(
            (at(2.).particles, at(2.).center, at(2.).size),
            (9, (10., 20.), 32.)
        );
        assert_eq!(
            Response::new(-1., 600.)
                .vanishing((0., 0.), 32., 7, 30.)
                .spread,
            0.
        );
        // None draws the sober fade: the pose of a Fade.
        for step in 0..=10 {
            let p = step as f32 / 10.;
            assert_eq!(
                unpin_pieces(UnpinAnimation::None, p, &vanishing()),
                unpin_pieces(UnpinAnimation::Fade, p, &vanishing())
            );
            assert_eq!(
                ungroup_pieces(UngroupAnimation::None, p, 4, &vanishing()),
                ungroup_pieces(UngroupAnimation::Fade, p, 4, &vanishing())
            );
        }
    }

    #[test]
    fn a_pose_two_situations_share_is_one_function_with_the_constants_of_each() {
        // Fade is the same fade in a closing window that leaves, an unpin and an ungroup.
        for step in 0..=10 {
            let p = step as f32 / 10.;
            let fade = fade_out(p);
            assert!(close(
                effect().leave_pose(CloseAnimation::Fade, p * 180.).opacity,
                1. - fade
            ));
            if let Some(Piece::Picture { opacity, .. }) =
                unpin_pieces(UnpinAnimation::Fade, p, &vanishing())
                    .first()
                    .copied()
            {
                assert!(close(opacity, 1. - fade));
            }
        }
        // Pulse and Ripple are the launch's and the focus's, at the share of each.
        assert!(close(pulse_grow(10., 1., 0.5), 10.) && close(pulse_grow(10., 0.3, 0.5), 3.));
        let launch = ripple_ring(8., 9., 0.5).unwrap();
        let focus = ripple_ring(6., 9., 0.5).unwrap();
        assert!(close(launch.opacity, focus.opacity) && launch.outset > focus.outset);
        assert!(ripple_ring(8., 0., 0.5).is_none());
    }

    const ATTENTIONS: [AttentionAnimation; 7] = [
        AttentionAnimation::Glow,
        AttentionAnimation::Pulse,
        AttentionAnimation::Bounce,
        AttentionAnimation::Ring,
        AttentionAnimation::Wiggle,
        AttentionAnimation::Breathe,
        AttentionAnimation::Dot,
    ];

    /// The attention pose at `t` ms of a cycle, at the default tuning.
    fn attention_at(animation: AttentionAnimation, t: f32) -> AttentionPose {
        effect().attention(animation, t, ATTENTION_PERIOD_MS)
    }

    /// The Glow is the halo the Effect `gloof-dock-attention` always pulsed: nothing at the start, full
    /// at mid-period, in a sine, with the same period.
    #[test]
    fn the_glow_is_the_pulse_of_the_former_attention_effect() {
        for step in 0..=22 {
            let t = step as f32 * 50.;
            let glow = attention_at(AttentionAnimation::Glow, t).glow;
            let former = 0.5 - 0.5 * (t / 1_100. * TAU).cos();
            assert!(close(glow, former.clamp(0., 1.)), "{t}: {glow} {former}");
        }
        assert!(close(attention_at(AttentionAnimation::Glow, 0.).glow, 0.));
        assert!(close(attention_at(AttentionAnimation::Glow, 550.).glow, 1.));
        // Nothing but the halo moves.
        assert_eq!(
            attention_at(AttentionAnimation::Glow, 300.).pose,
            Pose::REST
        );
    }

    /// Every attention animation repeats, each cycle starts and ends at rest, and what is drawn stays
    /// within bounds whatever the period and the intensity.
    #[test]
    fn every_attention_animation_is_bounded_in_its_cycle_and_loops() {
        for animation in ATTENTIONS {
            for (intensity, period) in [(0.5, 200.), (1., 1_100.), (2., 1_100.), (2., 5_000.)] {
                let response = Response::new(intensity, 600.).within(6.);
                let cycle = response.attention_cycle_ms(animation, period);
                assert!(cycle >= period.clamp(200., 5_000.), "{animation:?}");
                for step in 0..=80 {
                    let t = cycle * step as f32 / 80.;
                    let here = response.attention(animation, t, period);
                    // It loops: the same pose one cycle later.
                    if step < 80 {
                        let next = response.attention(animation, t + cycle, period);
                        assert!(
                            close(here.glow, next.glow)
                                && close(here.dot, next.dot)
                                && close(here.pose.lift, next.pose.lift)
                                && close(here.pose.slide, next.pose.slide)
                                && close(here.pose.grow, next.pose.grow),
                            "{animation:?} {t}"
                        );
                    }
                    let (pose, unit) = (here.pose, 10. * intensity);
                    assert!(
                        (0.0..=1.0).contains(&here.glow) && (0.0..=1.0).contains(&here.dot),
                        "{animation:?} {here:?}"
                    );
                    assert!(pose.lift >= 0. && pose.lift <= unit + 1e-3, "{animation:?}");
                    assert!(pose.slide.abs() <= 3. * intensity + 1e-3, "{animation:?}");
                    assert!(pose.grow >= 0. && pose.grow <= 0.4 * unit + 1e-3);
                    assert!(pose.veil >= 0. && pose.veil <= LIGHT_UP_VEIL_MAX);
                    assert!(
                        pose.opacity == 1. && pose.scale == 1.,
                        "the icon is not dimmed"
                    );
                    if let Some(ring) = pose.ring {
                        assert!(ring.outset <= 6. + 1e-3 && ring.closed(), "{ring:?}");
                    }
                }
                // Every cycle starts at rest (a Dot never goes below its floor).
                let start = response.attention(animation, 0., period);
                let rest = if animation == AttentionAnimation::Dot {
                    AttentionPose {
                        dot: ATTENTION_DOT_FLOOR,
                        ..AttentionPose::REST
                    }
                } else {
                    AttentionPose::REST
                };
                // (A ring is born on the outline of the icon, where it has not spread yet.)
                let born = Pose {
                    ring: None,
                    ..start.pose
                };
                assert!(
                    close(start.dot, rest.dot) && close(start.glow, 0.) && born.at_rest(),
                    "{animation:?}"
                );
                if let Some(ring) = start.pose.ring {
                    assert!(close(ring.outset, 0.), "{ring:?}");
                }
            }
        }
        // None does nothing, at any time.
        assert!(attention_at(AttentionAnimation::None, 500.).at_rest());
        assert_eq!(
            effect().attention_cycle_ms(AttentionAnimation::None, 1_100.),
            0.
        );
        assert_eq!(
            effect().attention_beat(AttentionAnimation::None, 10., 1_100.),
            AttentionBeat::Still
        );
    }

    fn attention_at_with(animation: AttentionAnimation, t: f32, period: f32) -> AttentionPose {
        effect().within(6.).attention(animation, t, period)
    }

    /// A hop, a shake and a ring are over well before the next beat: the period is never shorter than
    /// a beat and a rest, so the cadence stays calm whatever the period asked for.
    #[test]
    fn a_beat_is_followed_by_a_rest_whatever_the_period_asked_for() {
        for animation in [
            AttentionAnimation::Bounce,
            AttentionAnimation::Wiggle,
            AttentionAnimation::Ring,
        ] {
            let beat = animation.beat_ms();
            assert!(animation.beats() && beat > 0., "{animation:?}");
            for period in [200., 600., 1_100., 5_000.] {
                let cycle = effect().attention_cycle_ms(animation, period);
                assert!(cycle >= beat + ATTENTION_REST_MS, "{animation:?} {period}");
                assert!(cycle >= period, "the period is a floor, never lowered");
                // At rest from the end of the beat to the end of the cycle.
                for step in 0..10 {
                    let t = beat + (cycle - beat) * step as f32 / 10.;
                    assert!(attention_at_with(animation, t, period).at_rest(), "{t}");
                }
                // The frames: moving during the beat, then one wake-up for the whole rest.
                assert_eq!(
                    effect().attention_beat(animation, beat - 1., period),
                    AttentionBeat::Moving
                );
                match effect().attention_beat(animation, beat + 10., period) {
                    AttentionBeat::Resting(left) => {
                        assert!(close(left, cycle - beat - 10.), "{left}");
                    }
                    other => panic!("{animation:?}: {other:?}"),
                }
                assert_eq!(
                    effect().attention_beat(animation, cycle + 1., period),
                    AttentionBeat::Moving,
                    "the next beat has begun"
                );
            }
        }
        // The others breathe: a frame is always due, there is no rest to sleep through.
        for animation in [
            AttentionAnimation::Glow,
            AttentionAnimation::Pulse,
            AttentionAnimation::Breathe,
            AttentionAnimation::Dot,
        ] {
            assert!(!animation.beats() && animation.beat_ms() == 0.);
            assert_eq!(
                effect().attention_beat(animation, 700., 1_100.),
                AttentionBeat::Moving
            );
            assert!(close(
                effect().attention_cycle_ms(animation, 1_100.),
                1_100.
            ));
            assert!(
                close(effect().attention_cycle_ms(animation, 10.), 200.),
                "held in range"
            );
            assert!(close(
                effect().attention_cycle_ms(animation, 90_000.),
                5_000.
            ));
        }
    }

    /// Each animation moves what it says it moves, by what the constants say, and the intensity scales
    /// the swell, the hop, the shake and the ring.
    #[test]
    fn each_attention_animation_draws_its_own_pose_at_the_scale_of_the_intensity() {
        let at = |animation, t: f32, intensity: f32| {
            Response::new(intensity, 600.)
                .within(6.)
                .attention(animation, t, 1_100.)
        };
        // Pulse: 40 % of the unit at mid-cycle, no halo.
        let pulse = at(AttentionAnimation::Pulse, 550., 1.);
        assert!(close(pulse.pose.grow, 4.) && pulse.glow == 0.);
        assert!(close(at(AttentionAnimation::Pulse, 550., 2.).pose.grow, 8.));
        // Bounce: a unit high at the top of the first hop, 40 % of it at the second.
        let first = at(
            AttentionAnimation::Bounce,
            ATTENTION_BOUNCE_FIRST / 2. * ATTENTION_BOUNCE_MS,
            1.,
        );
        assert!(close(first.pose.lift, 10.), "{first:?}");
        let second = at(
            AttentionAnimation::Bounce,
            (ATTENTION_BOUNCE_FIRST + (1. - ATTENTION_BOUNCE_FIRST) / 2.) * ATTENTION_BOUNCE_MS,
            1.,
        );
        assert!(close(second.pose.lift, 4.), "{second:?}");
        assert!(close(
            at(AttentionAnimation::Bounce, 100., 0.5).pose.lift,
            5. * parabola(100. / (ATTENTION_BOUNCE_FIRST * ATTENTION_BOUNCE_MS))
        ));
        // Wiggle: it goes both ways, along the Dock, and dies out.
        let swings: Vec<f32> = (0..42)
            .map(|step| {
                at(AttentionAnimation::Wiggle, step as f32 * 10., 1.)
                    .pose
                    .slide
            })
            .collect();
        assert!(swings.iter().any(|s| *s > 1.5) && swings.iter().any(|s| *s < -1.5));
        assert!(swings[0].abs() < 1e-3 && swings[41].abs() < 0.2);
        let peak =
            |from: usize, to: usize| swings[from..to].iter().map(|s| s.abs()).fold(0., f32::max);
        assert!(
            peak(0, 14) > peak(14, 28) && peak(14, 28) > peak(28, 42),
            "it dies out"
        );
        assert_eq!(at(AttentionAnimation::Wiggle, 100., 1.).pose.lift, 0.);
        // Ring: the ring of a Ripple, one per cycle, held by the room.
        let ring = at(AttentionAnimation::Ring, 400., 1.).pose.ring.unwrap();
        assert!(close(
            ring.opacity,
            ripple_ring(8., 6., 0.5).unwrap().opacity
        ));
        assert!(ring.outset <= 6.);
        assert!(
            at(AttentionAnimation::Ring, 900., 1.).pose.ring.is_none(),
            "it rests"
        );
        let wide = at(AttentionAnimation::Ring, 600., 2.).pose.ring.unwrap();
        assert!(wide.outset <= 6. + 1e-3, "never past the room it has");
        // Breathe: a veil, nothing moves; the intensity cannot make it denser than a Light up's cap.
        let breathe = at(AttentionAnimation::Breathe, 550., 1.).pose;
        assert!(close(breathe.veil, ATTENTION_BREATHE_VEIL));
        assert_eq!(
            Pose {
                veil: 0.,
                ..breathe
            },
            Pose::REST
        );
        assert!(at(AttentionAnimation::Breathe, 550., 2.).pose.veil <= LIGHT_UP_VEIL_MAX);
        // Dot: blinks between its floor and full.
        let dim = at(AttentionAnimation::Dot, 0., 1.).dot;
        let full = at(AttentionAnimation::Dot, 550., 1.).dot;
        assert!(close(dim, ATTENTION_DOT_FLOOR) && close(full, 1.));
        // The halo and the dot do not follow the intensity.
        assert_eq!(
            at(AttentionAnimation::Glow, 300., 0.5),
            at(AttentionAnimation::Glow, 300., 2.)
        );
        assert_eq!(
            at(AttentionAnimation::Dot, 300., 0.5),
            at(AttentionAnimation::Dot, 300., 2.)
        );
        // Pulse and Ripple are shared with the launch and the focus: same function, own share.
        assert!(close(pulse_grow(10., ATTENTION_PULSE_SHARE, 0.5), 4.));
        for animation in [
            AttentionAnimation::Glow,
            AttentionAnimation::Ring,
            AttentionAnimation::Dot,
        ] {
            assert!(animation.tints(), "{animation:?}");
        }
        for animation in [
            AttentionAnimation::Pulse,
            AttentionAnimation::Bounce,
            AttentionAnimation::Wiggle,
            AttentionAnimation::Breathe,
            AttentionAnimation::None,
        ] {
            assert!(!animation.tints(), "{animation:?}");
        }
    }

    /// With Windows animations off attention is still told, by a mark that does not move: a steady
    /// halo for every animation but the Dot, which stays a steady dot; None stays silent. A ring with no
    /// room is a halo.
    #[test]
    fn attention_is_never_told_by_nothing_and_never_moves_when_motion_is_off() {
        for animation in ATTENTIONS {
            let drawn = animation.drawn(6., true);
            let expected = if animation == AttentionAnimation::Dot {
                AttentionAnimation::Dot
            } else {
                AttentionAnimation::Glow
            };
            assert_eq!(drawn, expected, "{animation:?}");
            // A steady mark, at every instant the same.
            let still = attention_still(drawn);
            assert!(!still.at_rest(), "{animation:?} is told by something");
            assert_eq!(still.pose, Pose::REST, "nothing moves");
        }
        assert_eq!(
            attention_still(AttentionAnimation::Glow).glow,
            ATTENTION_STILL_GLOW
        );
        assert_eq!(attention_still(AttentionAnimation::Dot).dot, 1.);
        assert_eq!(
            AttentionAnimation::None.drawn(6., true),
            AttentionAnimation::None
        );
        assert!(attention_still(AttentionAnimation::None).at_rest());
        // Moving, every animation is drawn as it is, but a Ring that has no room.
        for animation in ATTENTIONS {
            let expected = if animation == AttentionAnimation::Ring {
                AttentionAnimation::Glow
            } else {
                animation
            };
            assert_eq!(animation.drawn(0., false), expected, "{animation:?}");
            assert_eq!(animation.drawn(6., false), animation, "{animation:?}");
        }
        assert_eq!(
            AttentionAnimation::Ring.drawn(1., false),
            AttentionAnimation::Ring
        );
    }
}
