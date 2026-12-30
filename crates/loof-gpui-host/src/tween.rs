//! Values that move from one target to the next over time, shared by the Dock, its modules and the
//! notification area.

use std::time::Instant;

use loof_style::easing::CubicBezier;

/// Transition of a value, restarting from its current value at each new target, with the
/// duration and easing of that target (like a retargeted CSS transition).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Transition {
    pub(crate) from: f32,
    pub(crate) to: f32,
    pub(crate) start: Instant,
    pub(crate) duration_ms: f32,
    pub(crate) easing: CubicBezier,
}

impl Transition {
    pub(crate) fn at_rest(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: Instant::now(),
            duration_ms: 0.,
            easing: CubicBezier::POP,
        }
    }
    pub(crate) fn value(&self, now: Instant) -> f32 {
        if self.duration_ms <= 0. {
            return self.to;
        }
        let elapsed = now.saturating_duration_since(self.start).as_secs_f32() * 1000.;
        let progress = self.easing.ease(elapsed / self.duration_ms);
        self.from + (self.to - self.from) * progress
    }
    pub(crate) fn running(&self, now: Instant) -> bool {
        self.from != self.to
            && now.saturating_duration_since(self.start).as_secs_f32() * 1000. < self.duration_ms
    }
    pub(crate) fn retarget(
        &mut self,
        to: f32,
        now: Instant,
        duration_ms: f32,
        easing: CubicBezier,
    ) {
        if self.to != to {
            *self = Self {
                from: self.value(now),
                to,
                start: now,
                duration_ms,
                easing,
            };
        }
    }
}

// ---- Style transitions ------------------------------------------------------------------
//
// A Bar or a Dock that receives a new style does not replace its resolved `Theme` at once: it
// blends from the displayed one to the new one. Sizes follow `POP` over `SIZE_MS` (they may
// overshoot by about a tenth of the travel), colours follow `EMPHASIZED` over `COLOR_MS`.

/// Duration of the size channel of a style change, in ms. A brand constant, not an
/// Effect: nothing reads it from a style.
pub(crate) const SIZE_MS: f32 = 340.;
/// Duration of the colour channel of a style change, in ms. A brand constant, not
/// an Effect.
pub(crate) const COLOR_MS: f32 = 200.;

/// Progress of a style change on each channel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mix {
    /// `POP`-eased progress, unclamped: below 0 or above 1 while it overshoots.
    pub size: f32,
    /// `size` kept in [0, 1], for what must not overshoot.
    pub bounded: f32,
    /// `EMPHASIZED`-eased progress in [0, 1].
    pub color: f32,
}

impl Mix {
    pub(crate) const START: Self = Self {
        size: 0.,
        bounded: 0.,
        color: 0.,
    };
    // Only the tests read the other end of the travel.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const END: Self = Self {
        size: 1.,
        bounded: 1.,
        color: 1.,
    };

    /// The progress `elapsed_ms` after the start of a change.
    pub(crate) fn at(elapsed_ms: f32) -> Self {
        if elapsed_ms <= 0. {
            return Self::START;
        }
        let size = if elapsed_ms >= SIZE_MS {
            1.
        } else {
            CubicBezier::POP.ease(elapsed_ms / SIZE_MS)
        };
        let color = if elapsed_ms >= COLOR_MS {
            1.
        } else {
            CubicBezier::EMPHASIZED.ease(elapsed_ms / COLOR_MS)
        };
        Self {
            size,
            bounded: size.clamp(0., 1.),
            color,
        }
    }
}

/// A value that can be blended toward another one. `blend(to, START)` is `self`, `blend(to, END)`
/// is `to`, and blending a value with itself gives it back, whatever the mix.
pub(crate) trait Blend {
    fn blend(&self, to: &Self, mix: Mix) -> Self;
}

/// Linear interpolation, exact at both ends and between equal values (no float drift).
fn lerp(from: f32, to: f32, t: f32) -> f32 {
    if from == to || t == 0. {
        from
    } else if t == 1. {
        to
    } else {
        from + (to - from) * t
    }
}

/// Whether `t` is an end of the travel, where nothing is clamped so the ends stay exact.
fn at_end(t: f32) -> bool {
    t == 0. || t == 1.
}

/// A painted length: follows `mix.size` (overshoot included) and never goes below 0.
pub(crate) fn length(from: f32, to: f32, mix: Mix) -> f32 {
    let value = lerp(from, to, mix.size);
    if at_end(mix.size) {
        return value;
    }
    // Never below 0, nor below the smaller end if that is itself negative.
    value.max(from.min(to).min(0.))
}

/// [`length`] of each side of an array (padding, corners, widths).
pub(crate) fn lengths<const N: usize>(from: &[f32; N], to: &[f32; N], mix: Mix) -> [f32; N] {
    std::array::from_fn(|i| length(from[i], to[i], mix))
}

/// A length that places the surface against the screen edge or the reserved band: no overshoot.
pub(crate) fn bounded(from: f32, to: f32, mix: Mix) -> f32 {
    lerp(from, to, mix.bounded)
}

/// A signed painted length (an offset, a spread, an angle): follows `mix.size`, no clamp.
pub(crate) fn signed(from: f32, to: f32, mix: Mix) -> f32 {
    lerp(from, to, mix.size)
}

/// An opacity or a strength in [0, 1]: follows `mix.color`.
pub(crate) fn unit(from: f32, to: f32, mix: Mix) -> f32 {
    let value = lerp(from, to, mix.color);
    if at_end(mix.color) {
        return value;
    }
    value.clamp(0., 1.)
}

/// Steps of a progress that drives something costly to redo for each distinct value (the image of
/// the grain): the colour channel of a change takes at most `STEPS + 1` values.
pub(crate) const STEPS: f32 = 32.;

/// `mix` with its colour progress snapped to 1/[`STEPS`]; exact at both ends.
pub(crate) fn stepped(mix: Mix) -> Mix {
    Mix {
        color: (mix.color * STEPS).round() / STEPS,
        ..mix
    }
}

/// A colour, blended in premultiplied alpha so that a fade from transparent never passes through
/// black, then un-premultiplied; channels stay in [0, 1].
pub(crate) fn color(from: loof_style::Rgba, to: loof_style::Rgba, mix: Mix) -> loof_style::Rgba {
    use loof_style::Rgba;
    let t = mix.color;
    if from == to || t == 0. {
        return from;
    }
    if t == 1. {
        return to;
    }
    let alpha = lerp(from.a, to.a, t).clamp(0., 1.);
    if alpha <= 0. {
        return Rgba::new(
            lerp(from.r, to.r, t).clamp(0., 1.),
            lerp(from.g, to.g, t).clamp(0., 1.),
            lerp(from.b, to.b, t).clamp(0., 1.),
            0.,
        );
    }
    let channel = |from_c: f32, to_c: f32| {
        let premultiplied = lerp(from_c * from.a, to_c * to.a, t);
        (premultiplied / alpha).clamp(0., 1.)
    };
    Rgba::new(
        channel(from.r, to.r),
        channel(from.g, to.g),
        channel(from.b, to.b),
        alpha,
    )
}

/// What cannot be blended (a kind, a switch, a count, a motion parameter): `to` once the colour
/// channel has passed its half.
pub(crate) fn pick<T: Clone>(from: &T, to: &T, mix: Mix) -> T {
    if mix.color >= 0.5 {
        to.clone()
    } else {
        from.clone()
    }
}

impl Blend for loof_style::Rgba {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        color(*self, *to, mix)
    }
}

/// Both sides blend; a side that appears or disappears is a discrete change.
impl<T: Blend + Clone> Blend for Option<T> {
    fn blend(&self, to: &Self, mix: Mix) -> Self {
        match (self, to) {
            (Some(from), Some(to)) => Some(from.blend(to, mix)),
            _ => pick(self, to, mix),
        }
    }
}

/// Transition of a whole resolved style: from the value displayed when the last change arrived to
/// the target, on the two channels of [`Mix`].
#[derive(Clone, Debug)]
pub(crate) struct StyleTransition<T> {
    from: T,
    to: T,
    start: Instant,
}

impl<T: Blend + Clone + PartialEq> StyleTransition<T> {
    pub(crate) fn at_rest(value: T) -> Self {
        Self {
            from: value.clone(),
            to: value,
            start: Instant::now(),
        }
    }

    /// Aims at `to`. The change starts from what is displayed at `now`, never from a jump; an
    /// `immediate` one (reduced motion, or a change that must not be seen) lands at once.
    pub(crate) fn retarget(&mut self, to: T, now: Instant, immediate: bool) {
        if immediate {
            // Nothing to cut short when it already rests there.
            if to == self.to && self.from == self.to {
                return;
            }
            self.from = to.clone();
        } else {
            if to == self.to {
                return;
            }
            self.from = self.value(now);
        }
        self.to = to;
        self.start = now;
    }

    fn elapsed_ms(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.start).as_secs_f32() * 1000.
    }

    pub(crate) fn value(&self, now: Instant) -> T {
        let elapsed = self.elapsed_ms(now);
        if self.from == self.to || elapsed >= SIZE_MS.max(COLOR_MS) {
            return self.to.clone();
        }
        self.from.blend(&self.to, Mix::at(elapsed))
    }

    pub(crate) fn target(&self) -> &T {
        &self.to
    }

    /// The Theme the running change started from: what was displayed when it arrived.
    pub(crate) fn from(&self) -> &T {
        &self.from
    }

    /// When the running change started; only meaningful while it runs.
    pub(crate) fn started_at(&self) -> Instant {
        self.start
    }

    /// Progress of the colour channel at `now`, in [0, 1]: 1 at rest and once the channel is done.
    pub(crate) fn color_progress(&self, now: Instant) -> f32 {
        let elapsed = self.elapsed_ms(now);
        if self.from == self.to || elapsed >= COLOR_MS {
            1.
        } else {
            Mix::at(elapsed).color
        }
    }

    /// Either channel is still moving.
    pub(crate) fn running(&self, now: Instant) -> bool {
        self.from != self.to && self.elapsed_ms(now) < SIZE_MS.max(COLOR_MS)
    }
}

/// Two changes that begin within this of each other (the messages of one Save) share a clock.
pub(crate) const SAME_TICK_MS: u64 = 50;

/// The instant a change that begins at `now` starts from: that of `other`, a change that began just
/// before it (the same Save), else `now`.
pub(crate) fn joined(now: Instant, other: Option<Instant>) -> Instant {
    match other {
        Some(start)
            if start <= now
                && now.duration_since(start) <= std::time::Duration::from_millis(SAME_TICK_MS) =>
        {
            start
        }
        _ => now,
    }
}

/// The thickness of a band while it grows or shrinks: from what was displayed to the target,
/// on the size channel. It sits against the screen edge, so it never overshoots: the progress is
/// bounded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Span {
    from: f32,
    to: f32,
    start: Instant,
}

impl Span {
    pub(crate) fn new(from: f32, to: f32, start: Instant) -> Self {
        Self { from, to, start }
    }

    pub(crate) fn to(&self) -> f32 {
        self.to
    }

    pub(crate) fn start(&self) -> Instant {
        self.start
    }

    /// The window holds this much for as long as the span lasts.
    pub(crate) fn hold(&self) -> f32 {
        self.from.max(self.to)
    }

    fn elapsed_ms(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.start).as_secs_f32() * 1000.
    }

    /// The thickness at `now`: always between the two ends, exactly the target once it is done.
    pub(crate) fn value(&self, now: Instant) -> f32 {
        let elapsed = self.elapsed_ms(now);
        if self.from == self.to || elapsed >= SIZE_MS {
            return self.to;
        }
        lerp(self.from, self.to, Mix::at(elapsed).bounded)
            .clamp(self.from.min(self.to), self.from.max(self.to))
    }

    pub(crate) fn running(&self, now: Instant) -> bool {
        self.from != self.to && self.elapsed_ms(now) < SIZE_MS
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use loof_style::Rgba;

    use super::*;

    /// A value with one length and one colour, to drive `StyleTransition`.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Probe {
        width: f32,
        color: Rgba,
    }

    impl Blend for Probe {
        fn blend(&self, to: &Self, mix: Mix) -> Self {
            Self {
                width: length(self.width, to.width, mix),
                color: color(self.color, to.color, mix),
            }
        }
    }

    const BLUE: Rgba = Rgba::new(0., 0., 1., 1.);
    const RED: Rgba = Rgba::new(1., 0., 0., 1.);

    fn small() -> Probe {
        Probe {
            width: 10.,
            color: BLUE,
        }
    }

    fn large() -> Probe {
        Probe {
            width: 30.,
            color: RED,
        }
    }

    fn after(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn blending_is_exact_at_both_ends_and_with_itself() {
        let (a, b) = (small(), large());
        assert_eq!(a.blend(&b, Mix::START), a);
        assert_eq!(a.blend(&b, Mix::END), b);
        for mix in [Mix::START, Mix::END, Mix::at(50.), Mix::at(120.)] {
            assert_eq!(a.blend(&a, mix), a);
        }
        // Values whose difference does not round trip.
        assert_eq!(length(0.1, 0.3, Mix::END), 0.3);
        assert_eq!(bounded(0.1, 0.3, Mix::END), 0.3);
    }

    #[test]
    fn the_colour_progress_follows_its_channel_and_rests_at_one() {
        let start = Instant::now();
        let mut style = StyleTransition::at_rest(small());
        assert_eq!(style.color_progress(start), 1., "at rest");
        style.retarget(large(), start, false);
        assert_eq!(style.from(), &small());
        assert_eq!(style.color_progress(start), 0.);
        let half = style.color_progress(after(start, 100));
        assert!(half > 0. && half < 1.);
        assert_eq!(style.color_progress(after(start, 200)), 1.);
        assert_eq!(style.color_progress(after(start, 300)), 1.);
    }

    /// What an image is rendered for: a blend takes a bounded number of distinct values, exact at
    /// both ends.
    #[test]
    fn a_stepped_blend_takes_a_bounded_number_of_values() {
        let seen: std::collections::BTreeSet<u32> = (0..=200)
            .map(|ms| stepped(Mix::at(ms as f32)).color.to_bits())
            .collect();
        assert!(seen.len() <= STEPS as usize + 1, "{} values", seen.len());
        assert!(seen.len() > 8, "still a gradation");
        assert_eq!(stepped(Mix::START).color, 0.);
        assert_eq!(stepped(Mix::END).color, 1.);
        assert_eq!(stepped(Mix::at(100.)).size, Mix::at(100.).size);
    }

    #[test]
    fn the_grain_of_a_glass_blend_is_stepped_and_its_tile_picked() {
        use crate::glass::Glass;
        let from = Glass {
            grain_opacity: 0.08,
            grain_size: 160.,
            grain_grey: false,
        };
        let to = Glass {
            grain_opacity: 0.3,
            grain_size: 90.,
            grain_grey: false,
        };
        let frames: Vec<Glass> = (0..=200)
            .map(|ms| from.blend(&to, Mix::at(ms as f32)))
            .collect();
        let grains: std::collections::BTreeSet<u32> = frames
            .iter()
            .map(|glass| glass.grain_opacity.to_bits())
            .collect();
        let tiles: std::collections::BTreeSet<u32> = frames
            .iter()
            .map(|glass| glass.grain_size.to_bits())
            .collect();
        assert!(grains.len() <= STEPS as usize + 1);
        assert_eq!(tiles.len(), 2, "the tile is one end or the other");
        assert_eq!(from.blend(&to, Mix::START), from);
        assert_eq!(from.blend(&to, Mix::END), to);
    }

    #[test]
    fn a_length_never_goes_negative_when_the_easing_undershoots() {
        let before = Mix {
            size: -0.1,
            bounded: 0.,
            color: 0.,
        };
        assert!(length(2., 0., before) > 2.);
        assert!(length(0., 2., before) >= 0.);
        assert_eq!(length(0., 2., before), 0.);
        // A signed one may.
        assert!(signed(0., 2., before) < 0.);
        // The bounded one does not move past its ends.
        assert_eq!(bounded(0., 2., before), 0.);
        let past = Mix {
            size: 1.1,
            bounded: 1.,
            color: 1.,
        };
        assert!(length(0., 2., past) > 2.);
        assert_eq!(bounded(0., 2., past), 2.);
    }

    #[test]
    fn the_size_channel_overshoots_and_the_bounded_one_does_not() {
        let overshoot = (0..=340)
            .map(|ms| Mix::at(ms as f32))
            .any(|mix| mix.size > 1. && mix.bounded == 1.);
        assert!(overshoot, "POP goes past its target before it settles");
        assert!((0..=340).all(|ms| (0.0..=1.0).contains(&Mix::at(ms as f32).color)));
    }

    #[test]
    fn colour_channels_stay_in_range() {
        let from = Rgba::new(0.9, 0.0, 1., 0.2);
        let to = Rgba::new(0., 1., 0.1, 1.);
        for mix in [
            Mix::at(10.),
            Mix {
                size: 0.,
                bounded: 0.,
                color: 0.5,
            },
            Mix {
                size: 0.,
                bounded: 0.,
                color: 0.99,
            },
        ] {
            let c = color(from, to, mix);
            for channel in [c.r, c.g, c.b, c.a] {
                assert!((0.0..=1.0).contains(&channel), "{c:?}");
            }
        }
        assert_eq!(
            unit(0.2, 1., Mix::at(40.)).clamp(0., 1.),
            unit(0.2, 1., Mix::at(40.))
        );
    }

    #[test]
    fn a_fade_from_transparent_has_no_dark_fringe() {
        let mid = Mix {
            size: 0.,
            bounded: 0.,
            color: 0.5,
        };
        let c = color(Rgba::TRANSPARENT, RED, mid);
        assert_eq!(
            c.r, 1.,
            "the red keeps its full value, it is only half there"
        );
        assert_eq!((c.g, c.b), (0., 0.));
        assert_eq!(c.a, 0.5);
    }

    #[test]
    fn what_cannot_blend_is_picked_at_half() {
        let before = Mix {
            size: 0.,
            bounded: 0.,
            color: 0.49,
        };
        let after = Mix {
            size: 0.,
            bounded: 0.,
            color: 0.5,
        };
        assert_eq!(pick(&"a", &"b", before), "a");
        assert_eq!(pick(&"a", &"b", after), "b");
        assert_eq!(Some(small()).blend(&None, Mix::END), None);
    }

    #[test]
    fn a_style_transition_ends_exactly_on_its_target() {
        let t0 = Instant::now();
        let mut transition = StyleTransition::at_rest(small());
        transition.retarget(large(), t0, false);
        assert!(transition.running(t0));
        assert!(transition.running(after(t0, 339)));
        assert_eq!(transition.value(after(t0, 340)), large());
        assert!(!transition.running(after(t0, 340)));
        assert_eq!(transition.value(after(t0, 5000)), large());
        assert_eq!(transition.target(), &large());
    }

    #[test]
    fn an_immediate_change_lands_at_once() {
        let t0 = Instant::now();
        let mut transition = StyleTransition::at_rest(small());
        transition.retarget(large(), t0, true);
        assert_eq!(transition.value(t0), large());
        assert!(!transition.running(t0));
        // The same target again is ignored.
        transition.retarget(large(), after(t0, 10), false);
        assert!(!transition.running(after(t0, 10)));
    }

    #[test]
    fn retargeting_in_flight_starts_from_what_is_displayed() {
        let t0 = Instant::now();
        let mut transition = StyleTransition::at_rest(small());
        transition.retarget(large(), t0, false);
        let now = after(t0, 120);
        let before = transition.value(now);
        let other = Probe {
            width: 4.,
            color: Rgba::new(0., 1., 0., 1.),
        };
        transition.retarget(other, now, false);
        assert_eq!(transition.value(now), before, "no jump");
        assert!(transition.running(now));
        assert_eq!(transition.value(after(now, 340)), other);
    }

    #[test]
    fn an_immediate_retarget_to_the_same_target_lands_at_once_while_it_runs() {
        let t0 = Instant::now();
        let mut transition = StyleTransition::at_rest(small());
        transition.retarget(large(), t0, false);
        let now = after(t0, 120);
        assert!(transition.running(now));
        transition.retarget(large(), now, true);
        assert!(!transition.running(now));
        assert_eq!(transition.value(now), large());
        // At rest, the same call changes nothing.
        transition.retarget(large(), after(now, 10), true);
        assert!(!transition.running(after(now, 10)));
    }

    #[test]
    fn colours_are_done_at_200_ms_while_sizes_still_move() {
        let t0 = Instant::now();
        let mut transition = StyleTransition::at_rest(small());
        transition.retarget(large(), t0, false);
        let mid = transition.value(after(t0, 200));
        assert_eq!(mid.color, RED, "the colour has arrived");
        assert_ne!(mid.width, 30., "the size is still moving");
        assert!(transition.running(after(t0, 200)));
    }
}
