//! The hill of the Dock's outline: how far the edge of the capsule that faces away from the
//! screen edge is raised along the row, so that the magnified icons stay inside the capsule.
//!
//! Pure f32 maths with no dependency and no notion of an edge: `along` is a distance along the row,
//! `height` is how far the outline stands above its resting level, away from the screen edge. The
//! Dock hands it the items that stand out of the resting capsule ([`Bump`]) and gets one profile,
//! whatever its edge: a bottom Dock raises its top edge, a left one its right edge, and the profile
//! of the same row is the same numbers.
//!
//! The profile is the one the spike drew: for each item the extra height it stands at, as a
//! plateau as wide as the item with short shoulders; the highest of them, blurred by a wide gaussian
//! so the result is one soft hill rather than a row of teeth, then lifted by whatever it takes for
//! the blurred hill to clear every item by a few pixels (measured after the blur, not forced per
//! frame), the lift easing in with the height so that it leaves no shoulder. The liquid is the
//! disturbance added on top ([`Profile::ripple`]).

/// What stands out of the resting capsule: an item or a Module button.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bump {
    /// Its centre along the row, in the same unit as the profile's `start`.
    pub center: f32,
    /// Half its width as drawn.
    pub half: f32,
    /// How far it stands above the resting edge by what the wave adds to it: the hill follows it.
    pub rise: f32,
    /// How far the highest point of it stands, the wave and the liquid's lift and tilt together:
    /// the edge never falls under it.
    pub top: f32,
}

/// What the hill is made of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// Width of the gaussian that rounds the hill, px: about an item's stride.
    pub sigma: f32,
    /// How far the hill clears the highest icon top, px: the liquid dips under it while it moves.
    pub clearance: f32,
    /// The most the outline may stand above its resting level, px: the room the window leaves.
    pub limit: f32,
    /// Width of the shoulder of each plateau, past the item's edge, px.
    pub shoulder: f32,
}

/// The width of the gaussian of the shape of the spike, in strides.
const ROUND_STRIDES: f32 = 0.9;

impl Shape {
    /// The shape of the spike, for items `stride` px apart.
    pub fn for_stride(stride: f32, limit: f32) -> Self {
        Self {
            // 0.45 left steps between items magnified by different amounts (owner, 2026-12-03).
            sigma: ROUND_STRIDES * stride.max(1.),
            clearance: 4.,
            limit,
            shoulder: 10.,
        }
    }
}

impl Shape {
    /// The same shape rounded by a gaussian `smoothness` item strides wide (the stride being what
    /// `for_stride` was given): a number that is not one leaves it as it is.
    pub fn rounded(mut self, smoothness: f32) -> Self {
        if smoothness.is_finite() {
            self.sigma = smoothness.max(0.) * self.sigma / ROUND_STRIDES;
        }
        self
    }

    /// The same shape standing `margin` px above the highest icon top.
    pub fn clearing(mut self, margin: f32) -> Self {
        if margin.is_finite() {
            self.clearance = margin.max(0.);
        }
        self
    }
}

/// Below this, a hill is no hill: the outline is the resting one, and nothing is drawn of it.
pub const FLAT: f32 = 0.05;

/// The radius of the corners of an icon as the Dock draws it, as a share of its size.
const ICON_ROUNDING: f32 = 0.22;

/// The tightest a corner of the rising edge gets to clear an icon beside it, px.
const TIGHTEST_CORNER: f32 = 2.;

/// The most samples across the row: more would say nothing the eye can see.
const MAX_SAMPLES: usize = 400;

/// The height of the outline at evenly spaced places along the row, kept between frames: the
/// buffers are laid again only when the row changes length.
#[derive(Clone, Debug, Default)]
pub struct Profile {
    start: f32,
    step: f32,
    heights: Vec<f32>,
    raw: Vec<f32>,
    kernel: Vec<f32>,
    peak: f32,
}

impl Profile {
    /// The samples, from `start` to `start + length`, edge to edge.
    pub fn heights(&self) -> &[f32] {
        &self.heights
    }

    /// The highest of them, px; 0 when the outline is the resting one.
    pub fn peak(&self) -> f32 {
        self.peak
    }

    /// The outline stands at its resting level everywhere.
    pub fn is_flat(&self) -> bool {
        self.peak < FLAT
    }

    /// The height at a place along the row, interpolated; the nearest sample outside it.
    pub fn at(&self, along: f32) -> f32 {
        let Some(last) = self.heights.len().checked_sub(1) else {
            return 0.;
        };
        if last == 0 || self.step <= 0. {
            return self.heights.first().copied().unwrap_or(0.);
        }
        let index = ((along - self.start) / self.step).clamp(0., last as f32);
        let low = (index.floor() as usize).min(last - 1);
        let t = index - low as f32;
        self.heights[low] * (1. - t) + self.heights[low + 1] * t
    }

    /// The place along the row of sample `index`.
    pub fn place(&self, index: usize) -> f32 {
        self.start + self.step * index as f32
    }

    /// Lays the hill of `bumps` over `length` px from `start`. All zero (and flat) when nothing
    /// stands out.
    pub fn build(&mut self, start: f32, length: f32, bumps: &[Bump], shape: &Shape) {
        let length = length.max(1.);
        let count = ((length / 2.).ceil() as usize + 1).clamp(2, MAX_SAMPLES);
        self.start = start;
        self.step = length / (count - 1) as f32;
        self.heights.clear();
        self.heights.resize(count, 0.);
        self.peak = 0.;
        if bumps.iter().all(|bump| bump.rise < FLAT) {
            return;
        }
        // The plateau of each item: its extra height over its width, falling off on short shoulders.
        self.raw.clear();
        let shoulder = shape.shoulder.max(1e-3);
        for index in 0..count {
            let x = start + self.step * index as f32;
            let highest = bumps
                .iter()
                .map(|bump| {
                    let past = ((x - bump.center).abs() - bump.half).max(0.);
                    bump.rise.max(0.) * (1. - smoothstep(past / shoulder))
                })
                .fold(0., f32::max);
            self.raw.push(highest);
        }
        // Blurred by a gaussian, the ends repeating their last sample.
        let reach = (3. * shape.sigma / self.step).ceil().max(1.) as i32;
        self.kernel.clear();
        self.kernel.extend((-reach..=reach).map(|tap| {
            let distance = tap as f32 * self.step / shape.sigma.max(1e-3);
            (-0.5 * distance * distance).exp()
        }));
        let weight: f32 = self.kernel.iter().sum();
        let last = count as i32 - 1;
        for index in 0..count as i32 {
            let sum: f32 = (-reach..=reach)
                .zip(&self.kernel)
                .map(|(tap, weight)| self.raw[(index + tap).clamp(0, last) as usize] * weight)
                .sum();
            self.heights[index as usize] = sum / weight;
        }
        // Lifted whole over its upper half, easing to nothing at its foot: the old lift went from
        // nothing to whole at a quarter of the peak, which bent the outline into a shoulder at that
        // height on each side. The top still stands the margin over the highest icon.
        let peak = self.heights.iter().copied().fold(0., f32::max);
        if peak > 1e-3 {
            for _ in 0..8 {
                let short = self.shortfall(bumps, shape.clearance, |bump| bump.top);
                if short <= 1e-3 {
                    break;
                }
                for height in &mut self.heights {
                    *height += short * smoothstep(*height / (0.5 * peak));
                }
            }
        }
        self.limit(shape.limit);
    }

    /// How far the hill falls short of clearing the top of every bump by `clearance`, px.
    fn shortfall(&self, bumps: &[Bump], clearance: f32, top: impl Fn(&Bump) -> f32) -> f32 {
        let mut worst = f32::MIN;
        for bump in bumps.iter().filter(|bump| bump.rise >= FLAT) {
            let clearance = ramped(clearance, bump.rise);
            for index in self.covered(bump) {
                worst = worst.max(top(bump) + clearance - self.heights[index]);
            }
        }
        worst
    }

    /// The samples under a bump.
    fn covered(&self, bump: &Bump) -> std::ops::RangeInclusive<usize> {
        self.around(bump.center, bump.half)
    }

    /// The samples from `center - half` to `center + half`.
    fn around(&self, center: f32, half: f32) -> std::ops::RangeInclusive<usize> {
        let last = self.heights.len().saturating_sub(1);
        // One sample more on each side: what lies between two samples is read from both.
        let low = ((center - half - self.start) / self.step).floor().max(0.) as usize;
        let high = ((center + half - self.start) / self.step).ceil().max(0.) as usize;
        low.min(last)..=high.min(last)
    }

    /// Rounds the ends of the hill as the corners of a capsule `across` px thick, whose corners on
    /// the rising edge have the radii `corners` (the start, the end), would round if they grew with
    /// the hill: each by as much as the hill stands there, up to half the length of the row
    /// and half the raised thickness, and no more than lets it clear every bump. A short capsule
    /// whose whole edge rises becomes a bubble; where the hill dies before the ends, nothing changes.
    /// Where the resting corner would cut an icon that the hill lifts beside it, the corner gets
    /// tighter instead. The corners the outline draws stay the resting ones: what the corner drops
    /// more is taken off the hill, what it drops less is added to it.
    pub fn round_ends(&mut self, bumps: &[Bump], clearance: f32, corners: [f32; 2], across: f32) {
        let Some(last) = self.heights.len().checked_sub(1) else {
            return;
        };
        if self.is_flat() || last == 0 {
            return;
        }
        let length = self.step * last as f32;
        for (end, corner) in [(0, corners[0]), (last, corners[1])] {
            let rest = corner.clamp(0., 0.5 * length.min(across.max(0.)));
            let height = self.heights[end];
            let most = (rest + height)
                .min(0.5 * length.min(across.max(0.) + height))
                .max(rest);
            // The widest corner that still clears the bumps, found by halving: grown from the
            // resting one, or tighter than it where the resting one would cut an icon.
            let grown = if self.clears(bumps, clearance, end, most) {
                most
            } else {
                let (mut low, mut high) = if self.clears(bumps, clearance, end, rest) {
                    (rest, most)
                } else {
                    (TIGHTEST_CORNER, rest)
                };
                for _ in 0..8 {
                    let middle = 0.5 * (low + high);
                    if self.clears(bumps, clearance, end, middle) {
                        low = middle;
                    } else {
                        high = middle;
                    }
                }
                low
            };
            if (grown - rest).abs() < 0.5 {
                continue;
            }
            for index in self.near(end, grown.max(rest)) {
                let reach = self.step * index.abs_diff(end) as f32;
                let lowered = self.heights[index] - (drop(reach, grown) - drop(reach, rest));
                self.heights[index] = lowered.max(0.);
            }
        }
        self.peak = self.heights.iter().copied().fold(0., f32::max);
    }

    /// The samples within `radius` of the sample `end`.
    fn near(&self, end: usize, radius: f32) -> std::ops::RangeInclusive<usize> {
        let last = self.heights.len() - 1;
        let span = (radius / self.step).ceil() as usize;
        if end == 0 {
            0..=span.min(last)
        } else {
            last.saturating_sub(span)..=last
        }
    }

    /// The corner at `end` grown from `rest` to `radius` leaves every bump cleared. The outline
    /// there is the hill lowered by the grown corner: what `round_ends` leaves, less the drop of the
    /// resting corner that the outline adds.
    fn clears(&self, bumps: &[Bump], clearance: f32, end: usize, radius: f32) -> bool {
        let near = self.near(end, radius);
        bumps.iter().filter(|bump| bump.rise >= FLAT).all(|bump| {
            let clearance = ramped(clearance, bump.rise);
            // An icon is drawn as a rounded square: its corners leave room to the corner of the
            // capsule. The clearance is kept all around it, across the slope of a corner too: the
            // icon grown by it, its corners rounder by as much.
            let rounding = ICON_ROUNDING * 2. * bump.half + clearance;
            let half = bump.half + clearance;
            self.around(bump.center, half)
                .filter(|index| near.contains(index))
                .all(|index| {
                    let side = half - (self.place(index) - bump.center).abs();
                    let needed = bump.top + clearance - drop(side.max(0.), rounding);
                    let reach = self.step * index.abs_diff(end) as f32;
                    self.heights[index] - drop(reach, radius) >= needed - 1e-3
                })
        })
    }

    /// Adds the disturbance `ripple(along)` of the liquid to the hill, then keeps the outline above
    /// every item (`floor` px over its highest point: never under it) and under the window.
    pub fn ripple(&mut self, bumps: &[Bump], floor: f32, limit: f32, ripple: impl Fn(f32) -> f32) {
        if self.heights.is_empty() {
            return;
        }
        for index in 0..self.heights.len() {
            let place = self.start + self.step * index as f32;
            self.heights[index] += ripple(place);
        }
        for bump in bumps.iter().filter(|bump| bump.top > 0.) {
            for index in self.covered(bump) {
                self.heights[index] = self.heights[index].max(bump.top + floor);
            }
        }
        self.limit(limit);
    }

    /// Keeps the heights between 0 and `limit`, and finds the peak.
    fn limit(&mut self, limit: f32) {
        let limit = limit.max(0.);
        for height in &mut self.heights {
            *height = height.clamp(0., limit);
        }
        self.peak = self.heights.iter().copied().fold(0., f32::max);
    }
}

/// How far a corner of `radius` drops an edge `reach` px from its end.
fn drop(reach: f32, radius: f32) -> f32 {
    if radius <= 0. || reach >= radius {
        return 0.;
    }
    radius - (radius * radius - (radius - reach).powi(2)).max(0.).sqrt()
}

/// The clearance a bump that rises by `rise` gets: it comes in with the bump, so that the hill
/// does not jump to it when the bump appears.
fn ramped(clearance: f32, rise: f32) -> f32 {
    clearance * (rise / (2. * clearance.max(1e-3))).min(1.)
}

fn smoothstep(t: f32) -> f32 {
    let s = t.clamp(0., 1.);
    s * s * (3. - 2. * s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: f32 = 56.;
    const GAP: f32 = 14.;

    fn shape() -> Shape {
        Shape::for_stride(SIZE + GAP, 200.)
    }

    /// Nine items, `pitch` apart from `first`, the one at `peak_at` grown by `scale` from its
    /// bottom edge: the bumps of a row the pointer is on.
    fn row(peak_at: usize, scale: f32) -> Vec<Bump> {
        (0..9)
            .map(|index| {
                let from = (index as f32 - peak_at as f32).abs();
                let grown = 1. + (scale - 1.) * (from * 0.9).min(1.).mul_add(-1., 1.).max(0.);
                let rise = SIZE * (grown - 1.);
                Bump {
                    center: 100. + index as f32 * (SIZE + GAP),
                    half: SIZE * grown / 2.,
                    rise,
                    top: rise,
                }
            })
            .collect()
    }

    fn built(bumps: &[Bump]) -> Profile {
        let mut profile = Profile::default();
        profile.build(0., 800., bumps, &shape());
        profile
    }

    #[test]
    fn nothing_stands_out_at_rest() {
        let profile = built(&row(4, 1.));
        assert!(profile.is_flat());
        assert!(profile.heights().iter().all(|h| *h == 0.));
        assert_eq!(profile.peak(), 0.);
        assert!(!profile.heights().is_empty());
    }

    #[test]
    fn the_hill_clears_every_icon_by_the_clearance_and_dies_away_from_it() {
        let bumps = row(4, 2.);
        let profile = built(&bumps);
        assert!(profile.peak() > 40., "{}", profile.peak());
        for bump in bumps.iter().filter(|bump| bump.rise >= FLAT) {
            let mut x = bump.center - bump.half;
            while x <= bump.center + bump.half {
                assert!(
                    profile.at(x) >= bump.top + 3.5,
                    "{x}: {} under {}",
                    profile.at(x),
                    bump.top
                );
                x += 1.;
            }
        }
        // Far from the grown icon, the outline is back at its resting level.
        assert!(profile.at(10.) < 1.5, "{}", profile.at(10.));
        assert!(profile.at(790.) < 1.5, "{}", profile.at(790.));
    }

    #[test]
    fn the_hill_hugs_the_icons_with_a_few_pixels_not_a_tent() {
        let bumps = row(4, 2.);
        let profile = built(&bumps);
        let top = bumps[4].top;
        let highest = profile.at(bumps[4].center);
        assert!(
            highest <= top + 30.,
            "{highest} is far above the icon at {top}"
        );
    }

    /// The lift that clears the icons keeps the hill round. An even lift of its upper part
    /// bent the outline sharply where it stopped, a shoulder on each side of the wave.
    #[test]
    fn the_lift_leaves_no_shoulder() {
        let profile = built(&row(4, 2.));
        let sharpest = profile
            .heights()
            .windows(3)
            .map(|three| (three[2] - 2. * three[1] + three[0]).abs())
            .fold(0., f32::max);
        assert!(
            sharpest < 0.3,
            "the outline bends by {sharpest} px in a sample"
        );
    }

    /// A capsule as short as its one magnified icon rounds its ends into a bubble, and still
    /// clears the icon.
    #[test]
    fn a_short_capsule_rounds_into_a_bubble() {
        let bump = Bump {
            center: 40.,
            half: 32.,
            rise: 30.,
            top: 30.,
        };
        let mut profile = Profile::default();
        profile.build(0., 80., &[bump], &shape());
        let before = profile.heights().to_vec();
        profile.round_ends(&[bump], 4., [12., 12.], 48.);
        let after = profile.heights();
        let last = after.len() - 1;
        assert!(after[0] < before[0] - 5., "{} from {}", after[0], before[0]);
        assert!(
            after[last] < before[last] - 5.,
            "{} from {}",
            after[last],
            before[last]
        );
        // The middle stays. The outline as drawn, the resting corners dropping it, keeps its
        // clearance from the icon all around, across the slope of a corner too.
        assert_eq!(after[last / 2], before[last / 2]);
        let rounding = ICON_ROUNDING * 2. * bump.half;
        let mut x = 0.;
        while x <= 80. {
            let y = profile.at(x) - drop(x.min(80. - x), 12.);
            // Distance to the icon: a rounded square standing up to `top` (y up).
            let (qx, qy) = (
                (x - bump.center).abs() - (bump.half - rounding),
                y - (bump.top - rounding),
            );
            let away = qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) - rounding;
            assert!(away >= 4. - 0.5, "{x}: {y} is {away} px from the icon");
            x += 0.5;
        }
    }

    #[test]
    fn a_long_capsule_keeps_its_ends_where_the_hill_does_not_reach_them() {
        let bumps = row(4, 2.);
        let mut profile = built(&bumps);
        let before = profile.heights().to_vec();
        profile.round_ends(&bumps, 4., [18., 18.], 64.);
        assert_eq!(profile.heights(), before.as_slice());
    }

    #[test]
    fn the_slope_is_bounded_everywhere() {
        for peak_at in 0..9 {
            let profile = built(&row(peak_at, 2.));
            let heights = profile.heights();
            let step = profile.place(1) - profile.place(0);
            let steepest = heights
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).abs() / step)
                .fold(0., f32::max);
            assert!(steepest < 2.0, "item {peak_at}: slope {steepest}");
        }
    }

    #[test]
    fn the_hill_moves_smoothly_with_the_pointer() {
        let mut last: Option<Vec<f32>> = None;
        for frame in 0..=70 {
            let pointer = frame as f32;
            // A row whose magnification follows a pointer that moves 1 px per frame.
            let bumps: Vec<Bump> = (0..9)
                .map(|index| {
                    let center = 100. + index as f32 * (SIZE + GAP);
                    let near =
                        1. + (2. - 1.) * (1. - ((center - 100. - pointer).abs() / 100.).min(1.));
                    let rise = SIZE * (near - 1.);
                    Bump {
                        center,
                        half: SIZE * near / 2.,
                        rise,
                        top: rise,
                    }
                })
                .collect();
            let heights = built(&bumps).heights().to_vec();
            if let Some(before) = &last {
                let jump = before
                    .iter()
                    .zip(&heights)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0., f32::max);
                assert!(jump < 3., "frame {frame}: the hill jumped by {jump} px");
            }
            last = Some(heights);
        }
    }

    #[test]
    fn the_outline_never_leaves_the_room_the_window_has() {
        let mut profile = Profile::default();
        let tight = Shape {
            limit: 30.,
            ..shape()
        };
        profile.build(0., 800., &row(4, 2.), &tight);
        assert!(profile.peak() <= 30.);
        assert!(profile.heights().iter().all(|h| (0.0..=30.).contains(h)));
        profile.ripple(&row(4, 2.), 1., 30., |_| 50.);
        assert!(profile.peak() <= 30.);
    }

    #[test]
    fn the_liquid_ripples_the_edge_but_never_cuts_an_icon() {
        let bumps = row(4, 2.);
        let mut profile = built(&bumps);
        profile.ripple(&bumps, 1., 200., |x| -9. * (x / 25.).sin());
        for bump in bumps.iter().filter(|bump| bump.rise >= FLAT) {
            let mut x = bump.center - bump.half;
            while x <= bump.center + bump.half {
                assert!(profile.at(x) >= bump.top + 0.9, "{x}");
                x += 2.;
            }
        }
        // Calm water over flat ground leaves the resting outline; a swell shows.
        let mut flat = built(&row(4, 1.));
        flat.ripple(&row(4, 1.), 1., 200., |_| 0.);
        assert!(flat.is_flat());
        flat.ripple(&row(4, 1.), 1., 200., |x| {
            if (300. ..340.).contains(&x) { 5. } else { 0. }
        });
        assert!((flat.peak() - 5.).abs() < 1e-3);
        assert!(!flat.is_flat());
    }

    #[test]
    fn a_hill_grows_from_nothing_as_a_bump_comes_out_of_the_capsule() {
        let mut last = 0.;
        for tenth in 1..=80 {
            let rise = tenth as f32 / 10.;
            let bump = Bump {
                center: 300.,
                half: 28.,
                rise,
                top: rise,
            };
            let peak = built(&[bump]).peak();
            assert!(peak < rise + 6., "{rise}: {peak}");
            assert!(peak + 2.5 >= last, "{rise}: {peak} after {last}");
            assert!(
                peak - last < 4.,
                "{rise}: the hill jumped from {last} to {peak}"
            );
            last = peak;
        }
    }

    #[test]
    fn the_buffers_are_laid_again_only_when_the_row_changes_length() {
        let mut profile = Profile::default();
        profile.build(0., 800., &row(4, 2.), &shape());
        let (heights, raw) = (profile.heights.as_ptr(), profile.raw.as_ptr());
        for scale in [1.5, 1.8, 2.] {
            profile.build(0., 800., &row(3, scale), &shape());
        }
        assert_eq!(profile.heights.as_ptr(), heights);
        assert_eq!(profile.raw.as_ptr(), raw);
    }

    #[test]
    fn the_profile_follows_the_row_not_the_edge() {
        // The same bumps, 200 px later: the same hill, 200 px later.
        let bumps = row(4, 2.);
        let moved: Vec<Bump> = bumps
            .iter()
            .map(|bump| Bump {
                center: bump.center + 200.,
                ..*bump
            })
            .collect();
        let mut a = Profile::default();
        a.build(0., 800., &bumps, &shape());
        let mut b = Profile::default();
        b.build(200., 800., &moved, &shape());
        for (x, y) in a.heights().iter().zip(b.heights()) {
            assert!((x - y).abs() < 1e-3);
        }
    }

    /// An icon lifted beside the end of the capsule keeps its clearance from the outline as
    /// drawn, across the slope of the corner too, whether the corner grows or gets tighter.
    #[test]
    fn the_corner_keeps_its_clearance_from_an_icon_beside_it() {
        for (half, corner) in [(32f32, 12f32), (36., 18.), (37., 24.), (35., 32.)] {
            let bump = Bump {
                center: 40.,
                half,
                rise: 30.,
                top: 30.,
            };
            let mut profile = Profile::default();
            profile.build(0., 80., &[bump], &shape());
            profile.round_ends(&[bump], 4., [corner, corner], 64.);
            let rounding = ICON_ROUNDING * 2. * half;
            let mut x = 0.;
            while x <= 80. {
                let y = profile.at(x) - drop(x.min(80. - x), corner);
                let (qx, qy) = ((x - 40.).abs() - (half - rounding), y - (30. - rounding));
                let away = qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) - rounding;
                assert!(
                    away >= 3.5,
                    "{half}, {corner}: {x}, {y} is {away} px from the icon"
                );
                x += 0.25;
            }
        }
    }
}
