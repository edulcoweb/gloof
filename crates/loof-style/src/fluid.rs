//! "Liquid" motion: a 1D liquid surface, pure f32 maths with no dependency and no notion of what
//! floats on it (a Dock, a popup, ...).
//!
//! # Surface
//! [`Surface`] is a row of columns along an edge. Column `i` has height `h_i` (px, positive upwards)
//! and velocity `v_i` (px/s); with `d_i = h_i - rest_i` its acceleration is
//!
//! ```text
//! a_i = -stiffness * d_i                      (pull to the rest level, 1/s^2)
//!       + tension / dx^2 * (d_i-1 - 2 d_i + d_i+1)   (neighbour coupling, wave speed = sqrt(tension) px/s)
//!       - damping * v_i                       (velocity loss, 1/s)
//!       + smoothing / dx^2 * (v_i-1 - 2 v_i + v_i+1) (viscosity: short ripples die first, px^2/s)
//! ```
//!
//! Coupling acts on the deviation from the rest level, so the surface converges exactly to the rest
//! profile whatever its shape. Ends are free (reflecting): a missing neighbour is the column itself.
//! The state advances in fixed substeps of 1/240 s (semi-implicit Euler, with an accumulator), so the
//! result does not depend on the frame rate; the coupling and viscosity terms are clamped to the
//! stability limit of the substep, so any parameters stay stable.
//!
//! Presets, for a 600 px surface with 96 columns and a splash in the middle:
//! - [`SurfaceParams::WATER`]: wave speed 380 px/s, light damping: 5 swings of the centre (sign changes above 0.25 px), calm in about a second.
//! - [`SurfaceParams::HONEY`]: strongly overdamped: slow, at most one overshoot.
//! - [`SurfaceParams::MERCURY`]: stiff, fast waves, little viscosity: tight, quick, many ripples.

/// Physical character of a [`Surface`]; see the module doc for the equation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceParams {
    /// Pull of each column to its rest level, 1/s^2.
    pub stiffness: f32,
    /// Neighbour coupling = wave speed squared, (px/s)^2.
    pub tension: f32,
    /// Velocity loss, 1/s.
    pub damping: f32,
    /// Extra loss of short ripples (viscosity), px^2/s.
    pub smoothing: f32,
}

impl SurfaceParams {
    /// Lively: ~2.7 Hz sloshing, waves at 380 px/s, calm in about a second.
    pub const WATER: Self = Self {
        stiffness: 280.,
        tension: 144_400.,
        damping: 7.,
        smoothing: 300.,
    };
    /// Overdamped: a slow, syrupy return without ringing.
    pub const HONEY: Self = Self {
        stiffness: 120.,
        tension: 40_000.,
        damping: 30.,
        smoothing: 1_500.,
    };
    /// Stiff and fast: tight, quick, many small ripples.
    pub const MERCURY: Self = Self {
        stiffness: 2_400.,
        tension: 640_000.,
        damping: 6.,
        smoothing: 100.,
    };
}

/// What the Dock's liquid Effect lets a person set of a surface: the bounds of its four
/// parameters, as the registry declares them (`effects.liquid.*`; a test of the host keeps
/// the two in step). Inside them the surface stays stable, and `Surface::step` clamps what it is
/// given anyway.
pub mod bounds {
    /// Pull to the rest level, 1/s^2.
    pub const STIFFNESS: (f32, f32) = (20., 6_000.);
    /// Wave speed, px/s (its square is the tension).
    pub const WAVE_SPEED: (f32, f32) = (50., 1_200.);
    /// Velocity loss, 1/s.
    pub const DAMPING: (f32, f32) = (1., 60.);
    /// Viscosity, px^2/s.
    pub const VISCOSITY: (f32, f32) = (0., 3_000.);
}

impl SurfaceParams {
    /// The speed of the waves, px/s: the square root of the tension.
    pub fn wave_speed(&self) -> f32 {
        self.tension.max(0.).sqrt()
    }

    /// The parameters a person sets (stiffness, wave speed in px/s, damping, viscosity), each held
    /// within [`bounds`]; anything that is not a number takes the water's value.
    pub fn from_controls(stiffness: f32, wave_speed: f32, damping: f32, viscosity: f32) -> Self {
        let held = |value: f32, (low, high): (f32, f32), fallback: f32| {
            if value.is_finite() {
                value.clamp(low, high)
            } else {
                fallback
            }
        };
        let speed = held(wave_speed, bounds::WAVE_SPEED, Self::WATER.wave_speed());
        Self {
            stiffness: held(stiffness, bounds::STIFFNESS, Self::WATER.stiffness),
            tension: speed * speed,
            damping: held(damping, bounds::DAMPING, Self::WATER.damping),
            smoothing: held(viscosity, bounds::VISCOSITY, Self::WATER.smoothing),
        }
    }
}

/// Fixed substep of the surface integration, s.
const SUBSTEP: f32 = 1. / 240.;
/// Most substeps run per `step` call (a long stall drops the rest instead of spiralling).
const MAX_SUBSTEPS: usize = 64;

/// A 1D liquid surface: a row of columns along an edge, each a damped spring pulled to its own rest
/// level and coupled to its neighbours, so a disturbance travels as a wave and dies in a few ripples.
#[derive(Clone, Debug)]
pub struct Surface {
    length: f32,
    heights: Vec<f32>,
    velocities: Vec<f32>,
    rest: Vec<f32>,
    accumulator: f32,
    last_params: SurfaceParams,
    scratch: Vec<f32>,
}

impl Surface {
    /// A flat surface `length` px long (at least 1 px), with `columns` columns (at least 2).
    pub fn new(length: f32, columns: usize) -> Self {
        let n = columns.max(2);
        Self {
            length: length.max(1.),
            heights: vec![0.; n],
            velocities: vec![0.; n],
            rest: vec![0.; n],
            accumulator: 0.,
            last_params: SurfaceParams::WATER,
            scratch: vec![0.; n],
        }
    }

    fn dx(&self) -> f32 {
        self.length / self.heights.len() as f32
    }

    fn center(&self, i: usize) -> f32 {
        (i as f32 + 0.5) * self.dx()
    }

    /// Changes the length keeping the state, resampled over the new length.
    pub fn resize(&mut self, length: f32) {
        let length = length.max(1.);
        if (length - self.length).abs() < f32::EPSILON {
            return;
        }
        let n = self.heights.len();
        let resample = |src: &[f32]| -> Vec<f32> {
            (0..n)
                .map(|i| {
                    // Same relative position in the old surface (the state stretches with it).
                    sample(src, (i as f32 + 0.5) / n as f32 * n as f32 - 0.5)
                })
                .collect()
        };
        self.heights = resample(&self.heights);
        self.velocities = resample(&self.velocities);
        self.rest = resample(&self.rest);
        self.length = length;
    }

    /// Sets the rest level of each column from its position `x` (px along the surface), e.g. the
    /// bump under a magnified item.
    pub fn set_rest(&mut self, f: impl Fn(f32) -> f32) {
        for i in 0..self.rest.len() {
            self.rest[i] = f(self.center(i));
        }
    }

    fn gauss(d: f32, width: f32) -> f32 {
        let s = width.max(0.5);
        (-0.5 * (d / s) * (d / s)).exp()
    }

    /// A splash: a gaussian velocity kick of peak `velocity` px/s (an item dropped in).
    pub fn impulse(&mut self, x: f32, velocity: f32, width: f32) {
        for i in 0..self.velocities.len() {
            self.velocities[i] += velocity * Self::gauss(self.center(i) - x, width);
        }
    }

    /// An instant gaussian displacement of peak `height` px (an item removed).
    pub fn displace(&mut self, x: f32, height: f32, width: f32) {
        for i in 0..self.heights.len() {
            self.heights[i] += height * Self::gauss(self.center(i) - x, width);
        }
    }

    /// A body at `x` moving sideways by `dx` px: raises a bow wave ahead (in the direction of
    /// motion) and a trough behind, each `width` wide, proportional to `amount` (px/s per px moved).
    pub fn push(&mut self, x: f32, dx: f32, width: f32, amount: f32) {
        let sign = dx.signum();
        let kick = amount * dx.abs();
        let (ahead, behind) = (x + sign * width, x - sign * width);
        for i in 0..self.velocities.len() {
            let c = self.center(i);
            self.velocities[i] +=
                kick * (Self::gauss(c - ahead, width) - Self::gauss(c - behind, width));
        }
    }

    /// Advances by `dt` seconds in fixed substeps (frame-rate independent, stable).
    pub fn step(&mut self, dt: f32, p: &SurfaceParams) {
        self.last_params = *p;
        if dt <= 0. {
            return;
        }
        self.accumulator += dt;
        let mut n = (self.accumulator / SUBSTEP) as usize;
        self.accumulator -= n as f32 * SUBSTEP;
        if n > MAX_SUBSTEPS {
            n = MAX_SUBSTEPS;
            self.accumulator = 0.;
        }
        let dx = self.dx();
        // Stability: wave term needs c*dt/dx < 1, viscosity needs 4*nu*dt/dx^2 < 2.
        let k = (dx / SUBSTEP).powi(2) * 0.9;
        let mut tension = p.tension.clamp(0., k) / (dx * dx);
        let mut smoothing = p.smoothing.clamp(0., 0.45 * dx * dx / SUBSTEP) / (dx * dx);
        let stiffness = p.stiffness.max(0.);
        let damping = (p.damping * SUBSTEP).clamp(0., 1.) / SUBSTEP;
        // The two limits above are not enough together: the shortest ripple (one column) of a
        // semi-implicit step is stable only if (4 tension + stiffness) dt^2 <= 4 - 2a, with
        // a = dt (damping + 4 smoothing) (a short surface, so small columns, with both at their
        // limit blew up). Viscosity gives way first, then tension; nothing changes when the margin
        // is there, which is the case of every preset on a surface of a few hundred px.
        let dt2 = SUBSTEP * SUBSTEP;
        let wave = (4. * tension + stiffness) * dt2;
        let a_max = (2. - wave / 1.8).min(1.8);
        smoothing = smoothing.min(((a_max - damping * SUBSTEP) / (4. * SUBSTEP)).max(0.));
        let a = SUBSTEP * (damping + 4. * smoothing);
        let allowed = 1.8 * (2. - a) / dt2;
        if 4. * tension + stiffness > allowed {
            tension = ((allowed - stiffness) / 4.).max(0.);
        }
        let m = self.heights.len();
        for _ in 0..n {
            for i in 0..m {
                let (l, r) = (i.saturating_sub(1), (i + 1).min(m - 1));
                let d = |j: usize| self.heights[j] - self.rest[j];
                let lap_d = d(l) - 2. * d(i) + d(r);
                let lap_v = self.velocities[l] - 2. * self.velocities[i] + self.velocities[r];
                self.scratch[i] = -stiffness * d(i) + tension * lap_d
                    - damping * self.velocities[i]
                    + smoothing * lap_v;
            }
            for i in 0..m {
                self.velocities[i] += self.scratch[i] * SUBSTEP;
                self.heights[i] += self.velocities[i] * SUBSTEP;
            }
        }
    }

    /// Height at `x` px, linearly interpolated (clamped at the ends).
    pub fn height(&self, x: f32) -> f32 {
        sample(&self.heights, x / self.dx() - 0.5)
    }

    /// `d height / dx` at `x` px (px per px), for tilting a floating item.
    pub fn slope(&self, x: f32) -> f32 {
        let u = (x / self.dx() - 0.5).clamp(0., (self.heights.len() - 1) as f32 - 1e-3);
        let i = u as usize;
        (self.heights[i + 1] - self.heights[i]) / self.dx()
    }

    pub fn heights(&self) -> &[f32] {
        &self.heights
    }

    /// Close to rest (every column within `epsilon` px) and slow (within `epsilon` px/s).
    pub fn settled(&self, epsilon: f32) -> bool {
        self.heights
            .iter()
            .zip(&self.rest)
            .zip(&self.velocities)
            .all(|((h, r), v)| (h - r).abs() <= epsilon && v.abs() <= epsilon)
    }

    /// Mechanical energy (per unit mass, px^2/s^2) under the last parameters stepped: kinetic plus
    /// the pull to rest plus the stretch between neighbours. Zero at rest.
    pub fn energy(&self) -> f32 {
        let p = self.last_params;
        let dx = self.dx();
        let d = |j: usize| self.heights[j] - self.rest[j];
        let mut e = 0.;
        for i in 0..self.heights.len() {
            e += 0.5 * self.velocities[i] * self.velocities[i] + 0.5 * p.stiffness * d(i) * d(i);
            if i + 1 < self.heights.len() {
                let s = (d(i + 1) - d(i)) / dx;
                e += 0.5 * p.tension * s * s * dx;
            }
        }
        e
    }
}

/// Linear interpolation of `values` at fractional index `u`, clamped.
fn sample(values: &[f32], u: f32) -> f32 {
    let u = u.clamp(0., (values.len() - 1) as f32);
    let i = (u as usize).min(values.len() - 2);
    let f = u - i as f32;
    values[i] * (1. - f) + values[i + 1] * f
}

/// What a floating item reads from the surface under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Float {
    /// Mean height under the footprint, px.
    pub lift: f32,
    /// Tilt, radians, positive when the surface rises towards +x, clamped to `max_tilt`.
    pub tilt: f32,
}

/// Lift and tilt of an item of `width` px centred on `center`, from the mean height over its
/// footprint and the slope across it.
pub fn float(surface: &Surface, center: f32, width: f32, max_tilt: f32) -> Float {
    let half = width.max(0.) * 0.5;
    let samples = 5;
    let lift = (0..samples)
        .map(|k| surface.height(center - half + width * k as f32 / (samples - 1) as f32))
        .sum::<f32>()
        / samples as f32;
    let tilt = if width > 1e-3 {
        let rise = surface.height(center + half) - surface.height(center - half);
        (rise / width).atan()
    } else {
        surface.slope(center).atan()
    };
    let m = max_tilt.abs();
    Float {
        lift,
        tilt: tilt.clamp(-m, m),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESETS: [(&str, SurfaceParams); 3] = [
        ("water", SurfaceParams::WATER),
        ("honey", SurfaceParams::HONEY),
        ("mercury", SurfaceParams::MERCURY),
    ];

    fn splashed(p: &SurfaceParams) -> Surface {
        let mut s = Surface::new(600., 96);
        s.step(SUBSTEP, p);
        s.impulse(300., 400., 40.);
        s
    }

    /// Runs `secs` at `fps`, returns (centre height samples, time of settling below 0.25 px for good).
    fn run(p: &SurfaceParams, secs: f32, fps: f32) -> (Vec<f32>, f32) {
        let mut s = splashed(p);
        let dt = 1. / fps;
        let mut centre = vec![];
        let mut last_loud = 0.;
        let steps = (secs * fps) as usize;
        for k in 0..steps {
            s.step(dt, p);
            centre.push(s.height(300.));
            if s.heights().iter().any(|h| h.abs() >= 0.25) {
                last_loud = (k + 1) as f32 * dt;
            }
        }
        (centre, last_loud)
    }

    fn ripples(centre: &[f32]) -> usize {
        // Count only visible swings: sign changes while the swing exceeds 0.25 px.
        let mut n = 0;
        let mut sign = 0.;
        for &h in centre {
            if h.abs() < 0.25 {
                continue;
            }
            if sign != 0. && h.signum() != sign {
                n += 1;
            }
            sign = h.signum();
        }
        n
    }

    #[test]
    fn measures() {
        for (name, p) in PRESETS {
            let (c, settle) = run(&p, 4., 240.);
            let peak = c.iter().fold(0f32, |a, h| a.max(h.abs()));
            println!(
                "{name}: ripples={} settle={settle:.2}s peak={peak:.2}",
                ripples(&c)
            );
        }
    }

    #[test]
    fn energy_never_grows_and_settles() {
        for (name, p) in PRESETS {
            let mut s = splashed(&p);
            // Symplectic Euler makes the energy jitter within an oscillation: compare the maxima of
            // successive 0.25 s windows instead of single samples.
            let mut prev = f32::MAX;
            let mut peak = 0f32;
            for _ in 0..20 {
                let mut window = 0f32;
                for _ in 0..60 {
                    s.step(1. / 240., &p);
                    window = window.max(s.energy());
                }
                assert!(
                    window <= prev * 1.02 + 1e-3,
                    "{name}: energy grew {prev} -> {window}"
                );
                prev = window;
                peak = peak.max(window);
            }
            assert!(peak > 0.);
            assert!(s.settled(0.25), "{name}: not settled after 5 s");
        }
    }

    #[test]
    fn frame_rate_independent() {
        for (name, p) in PRESETS {
            let (a, _) = run(&p, 1., 60.);
            let (b, _) = run(&p, 1., 144.);
            let (c, _) = run(&p, 1., 30.);
            let end = |v: &[f32]| *v.last().unwrap();
            assert!((end(&a) - end(&b)).abs() < 0.3, "{name} 60/144");
            assert!((end(&a) - end(&c)).abs() < 0.3, "{name} 60/30");
        }
    }

    #[test]
    fn impulse_travels() {
        let p = SurfaceParams::WATER;
        let mut s = splashed(&p);
        let (mut t_centre, mut t_far) = (None, None);
        let (mut a_centre, mut a_far) = (0f32, 0f32);
        for k in 0..240 {
            s.step(1. / 240., &p);
            let t = k as f32 / 240.;
            let (c, f) = (s.height(300.).abs(), s.height(450.).abs());
            a_centre = a_centre.max(c);
            a_far = a_far.max(f);
            if t_centre.is_none() && c > 0.1 {
                t_centre = Some(t);
            }
            if t_far.is_none() && f > 0.1 {
                t_far = Some(t);
            }
        }
        let (tc, tf) = (t_centre.unwrap(), t_far.unwrap());
        assert!(tf > tc, "far column must move later: {tc} vs {tf}");
        assert!(a_far < a_centre, "and smaller: {a_far} vs {a_centre}");
    }

    #[test]
    fn rest_profile_is_reached_and_overshoots_only_when_lively() {
        let bump = |x: f32| 20. * (-0.5 * ((x - 300.) / 50.).powi(2)).exp();
        let mut overshoot = [0f32; 2];
        for (k, p) in [SurfaceParams::WATER, SurfaceParams::HONEY]
            .iter()
            .enumerate()
        {
            let mut s = Surface::new(600., 96);
            s.set_rest(bump);
            for _ in 0..(6 * 240) {
                s.step(1. / 240., p);
                overshoot[k] = overshoot[k].max(s.height(300.) - 20.);
            }
            for i in 0..96 {
                let x = (i as f32 + 0.5) * 600. / 96.;
                assert!((s.heights()[i] - bump(x)).abs() < 0.1, "col {i} off rest");
            }
            assert!(s.settled(0.05));
        }
        assert!(
            overshoot[0] > 0.5,
            "water should overshoot: {}",
            overshoot[0]
        );
        assert!(overshoot[1] < 0.2, "honey should not: {}", overshoot[1]);
    }

    #[test]
    fn water_ripple_count_and_settle_time() {
        let (c, settle) = run(&SurfaceParams::WATER, 4., 240.);
        let n = ripples(&c);
        assert!((3..=5).contains(&n), "ripples {n}");
        assert!((0.8..=1.4).contains(&settle), "settle {settle}");
    }

    /// A short surface has small columns: the limits of the wave and of the viscosity, each fine
    /// alone, were unstable together (a Dock of four icons is 190 px long).
    #[test]
    fn short_surfaces_stay_stable() {
        for (name, p) in PRESETS {
            for length in [60., 120., 190., 300., 1500.] {
                let mut s = Surface::new(length, 96);
                s.step(SUBSTEP, &p);
                s.impulse(length / 2., 400., length / 8.);
                s.push(length / 3., 20., length / 8., 1.);
                let mut peak = 0f32;
                for _ in 0..(6 * 240) {
                    s.step(1. / 240., &p);
                    peak = peak.max(s.heights().iter().fold(0f32, |m, h| m.max(h.abs())));
                }
                assert!(peak < 50., "{name} {length}: peak {peak}");
                assert!(s.settled(0.25), "{name} {length}: not settled");
            }
        }
    }

    /// The four parameters of the Effect at each of their bounds, in every combination, on short and
    /// long surfaces: nothing blows up, and the water ends at rest.
    #[test]
    fn every_corner_of_the_bounds_is_stable() {
        use bounds::*;
        let corners = |(low, high): (f32, f32)| [low, high];
        for stiffness in corners(STIFFNESS) {
            for speed in corners(WAVE_SPEED) {
                for damping in corners(DAMPING) {
                    for viscosity in corners(VISCOSITY) {
                        let p = SurfaceParams::from_controls(stiffness, speed, damping, viscosity);
                        for length in [60., 190., 600., 1500.] {
                            let mut s = Surface::new(length, 96);
                            s.step(SUBSTEP, &p);
                            s.impulse(length / 2., 400. * stiffness.sqrt() / 16., length / 8.);
                            s.push(length / 3., 20., length / 8., 1.);
                            s.displace(length / 4., -3., length / 10.);
                            let mut peak = 0f32;
                            for _ in 0..(10 * 240) {
                                s.step(1. / 240., &p);
                                peak = peak.max(s.heights().iter().fold(0f32, |m, h| {
                                    assert!(h.is_finite(), "{p:?} {length}: not finite");
                                    m.max(h.abs())
                                }));
                            }
                            assert!(peak < 400., "{p:?} {length}: peak {peak}");
                            assert!(
                                s.heights().iter().all(|h| h.abs() < 5.),
                                "{p:?} {length}: still high after 10 s"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn controls_hold_within_bounds_and_the_presets_round_trip() {
        let p = SurfaceParams::from_controls(f32::NAN, 1e9, -5., 1e9);
        assert_eq!(p.stiffness, SurfaceParams::WATER.stiffness);
        assert_eq!(p.tension, bounds::WAVE_SPEED.1 * bounds::WAVE_SPEED.1);
        assert_eq!(p.damping, bounds::DAMPING.0);
        assert_eq!(p.smoothing, bounds::VISCOSITY.1);
        for preset in [
            SurfaceParams::WATER,
            SurfaceParams::HONEY,
            SurfaceParams::MERCURY,
        ] {
            let again = SurfaceParams::from_controls(
                preset.stiffness,
                preset.wave_speed(),
                preset.damping,
                preset.smoothing,
            );
            assert!((again.tension - preset.tension).abs() / preset.tension < 1e-4);
            assert_eq!(again.stiffness, preset.stiffness);
            assert_eq!(again.damping, preset.damping);
            assert_eq!(again.smoothing, preset.smoothing);
        }
    }

    #[test]
    fn float_reads_lift_and_tilt() {
        let mut s = Surface::new(600., 96);
        s.set_rest(|x| x * 0.1);
        for _ in 0..(8 * 240) {
            s.step(1. / 240., &SurfaceParams::WATER);
        }
        let f = float(&s, 300., 40., 0.5);
        assert!((f.lift - 30.).abs() < 0.5);
        assert!((f.tilt - 0.1f32.atan()).abs() < 0.01);
        assert!(float(&s, 300., 40., 0.01).tilt <= 0.01);
    }
}
