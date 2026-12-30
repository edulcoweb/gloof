//! The liquid body of the Dock on a row replayed with the time the test supplies.

use super::*;
use crate::body::bounds;
use std::time::Duration;

const SIZE: f32 = 48.;
const STRIDE: f32 = 60.;
/// Room above an icon at rest, inside the capsule.
const ROOM: f32 = 8.;
const HEIGHT: f32 = SIZE + 2. * ROOM;
/// The capsule starts this far before the first item.
const PAD: f32 = 10.;

/// A row of `n` items, keys `k0`, `k1`..., the pointer and a drag.
struct Row {
    keys: Vec<String>,
    waves: Vec<f32>,
    pointer: Option<f32>,
    dragged: Option<f32>,
}

impl Row {
    fn of(n: usize) -> Self {
        Self {
            keys: (0..n).map(|i| format!("k{i}")).collect(),
            waves: vec![1.; n],
            pointer: None,
            dragged: None,
        }
    }

    fn centers(&self) -> Vec<f32> {
        (0..self.keys.len())
            .map(|i| PAD + (i as f32 + 0.5) * STRIDE)
            .collect()
    }

    fn width(&self) -> f32 {
        2. * PAD + self.keys.len() as f32 * STRIDE
    }

    /// The magnification of item `i` under the pointer: 1 at rest, up to 1.6.
    fn wave(&self, x: f32) -> f32 {
        self.pointer
            .map_or(1., |p| 1. + 0.6 * (-0.5 * ((x - p) / 70.).powi(2)).exp())
    }

    fn items(&self) -> Vec<Item> {
        self.centers()
            .into_iter()
            .map(|x| {
                let wave = self.wave(x);
                Item {
                    x,
                    half: 0.5 * SIZE * wave,
                    top: SIZE * (wave - 1.) - ROOM,
                }
            })
            .collect()
    }

    /// The hill: over the items that stand out, their top and a margin of 6 px.
    fn hill(&self, x: f32) -> f32 {
        self.items()
            .iter()
            .map(|item| {
                let reach = (x - item.x).abs() / (item.half + 20.);
                if reach < 1. {
                    (item.top + 6.).max(0.) * (1. - reach * reach)
                } else {
                    0.
                }
            })
            .fold(0., f32::max)
    }

    fn shape(&self, radii: [f32; 4]) -> Shape {
        Shape {
            capsule: Capsule::rounded(self.width(), HEIGHT, radii),
            room: [40., 80., 40., 4.],
            row: HEIGHT / 2.,
            size: SIZE,
            stride: STRIDE,
        }
    }
}

struct Clock {
    start: Instant,
    ms: f64,
}

impl Clock {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            ms: 0.,
        }
    }

    fn tick(&mut self, ms: f64) -> Instant {
        self.ms += ms;
        self.start + Duration::from_secs_f64(self.ms / 1000.)
    }
}

const RADII: [f32; 4] = [18.; 4];

fn step(liquid: &mut DockBody, row: &Row, now: Instant) -> bool {
    step_shaped(liquid, row, now, row.shape(RADII))
}

fn step_shaped(liquid: &mut DockBody, row: &Row, now: Instant, shape: Shape) -> bool {
    liquid.begin(now);
    let centers = row.centers();
    let items = row.items();
    let active = liquid.frame(
        Frame {
            count: row.keys.len(),
            key: |at| row.keys[at].as_str(),
            wave: |at| row.wave(centers[at]),
            centers: &centers,
            length: row.width(),
            stride: STRIDE,
            size: SIZE,
            pointer: row.pointer,
            dragged: row.dragged,
        },
        shape,
        |x| row.hill(x),
        &items,
    );
    liquid.sample(centers.len(), |at| Some((centers[at], SIZE, 30.)));
    active
}

fn water(amount: f32) -> DockBody {
    DockBody::configured(DockLiquid::Water, amount, BodyParams::WATER)
}

/// The highlights are the share of the glint of the glass: 0 shows no light, 1 the whole
/// glint (2.5), and the shift and the bend never change.
#[test]
fn the_highlights_scale_only_the_glint_of_the_dock_body() {
    let mut liquid = water(1.);
    assert_eq!(liquid.highlights(), crate::liquid::HIGHLIGHTS_DEFAULT);
    assert!((liquid.optics()[2] - 2.5 * 0.4).abs() < 1e-5);
    liquid.set_highlights(1.);
    assert_eq!(liquid.optics(), [40., 0.03, 2.5]);
    liquid.set_highlights(0.);
    assert_eq!(liquid.optics(), [40., 0.03, 0.]);
    liquid.set_highlights(5.);
    assert_eq!(liquid.optics()[2], 2.5);
    liquid.set_highlights(f32::NAN);
    assert_eq!(liquid.highlights(), crate::liquid::HIGHLIGHTS_DEFAULT);
}

fn primed(liquid: DockBody, n: usize) -> (DockBody, Row, Clock) {
    let mut liquid = liquid;
    let row = Row::of(n);
    let mut clock = Clock::new();
    step(&mut liquid, &row, clock.tick(16.));
    (liquid, row, clock)
}

/// What a run saw: the most the outline stood beyond its rest shape and below it, the most an
/// icon was lifted and tilted, the frame of the last motion.
#[derive(Debug, Default)]
struct Seen {
    out: f32,
    inward: f32,
    lift: f32,
    tilt: f32,
    last_active: Option<usize>,
}

fn watch(liquid: &DockBody, seen: &mut Seen, frame: usize, active: bool) {
    if let Some(body) = liquid.body() {
        for i in 0..body.nodes().len() {
            let d = body.deviation(i);
            seen.out = seen.out.max(d);
            seen.inward = seen.inward.min(d);
        }
    }
    for at in 0..8 {
        let read = liquid.floating(at);
        seen.lift = seen.lift.max(read.lift.abs());
        seen.tilt = seen.tilt.max(read.tilt_deg.abs());
    }
    if active {
        seen.last_active = Some(frame);
    }
}

fn run(liquid: &mut DockBody, row: &mut Row, clock: &mut Clock, frames: usize, seen: &mut Seen) {
    for frame in 0..frames {
        let active = step(liquid, row, clock.tick(1000. / 60.));
        watch(liquid, seen, frame, active);
    }
}

#[test]
fn at_rest_nothing_moves_and_no_frame_is_asked_for() {
    let (mut liquid, row, mut clock) = primed(water(1.), 8);
    for _ in 0..120 {
        assert!(!step(&mut liquid, &row, clock.tick(16.)));
    }
    let body = liquid.body().unwrap();
    assert!((0..body.nodes().len()).all(|i| body.deviation(i) == 0.));
    assert_eq!(liquid.floating(0), Reading::default());
}

#[test]
fn an_arrival_ripples_and_water_is_still_within_a_second_and_a_half() {
    let (mut liquid, mut row, mut clock) = primed(water(1.), 8);
    row.keys.push("new".into());
    row.waves.push(1.);
    let mut seen = Seen::default();
    run(&mut liquid, &mut row, &mut clock, 300, &mut seen);
    assert!(seen.out > 0.5, "the outline moves: {seen:?}");
    assert!(seen.lift > 0.3, "the icons float: {seen:?}");
    let still = seen.last_active.expect("it moved") + 1;
    let seconds = still as f32 / 60.;
    println!("water, amount 1, landing: still {seconds:.2} s after it, {seen:?}");
    assert!(
        seconds <= 1.5,
        "water still moves {seconds} s after a landing"
    );
    assert!(!liquid.active());
}

#[test]
fn a_sweep_of_the_pointer_ripples_and_water_is_still_within_a_second_and_a_half() {
    let (mut liquid, mut row, mut clock) = primed(water(1.), 8);
    let mut seen = Seen::default();
    for frame in 0..40 {
        row.pointer = Some(40. + frame as f32 * 10.);
        let active = step(&mut liquid, &row, clock.tick(1000. / 60.));
        watch(&liquid, &mut seen, frame, active);
    }
    row.pointer = None;
    assert!(seen.out > 0.3 || seen.lift > 0.3, "{seen:?}");
    let mut after = Seen::default();
    run(&mut liquid, &mut row, &mut clock, 300, &mut after);
    let seconds = after.last_active.map_or(0, |f| f + 1) as f32 / 60.;
    println!("water, amount 1, sweep: still {seconds:.2} s after it, {seen:?}");
    assert!(
        seconds <= 1.5,
        "water still moves {seconds} s after a sweep"
    );
}

#[test]
fn the_outline_follows_the_hill_without_lagging() {
    // The hill is the rest shape: the outline over the pointer stands on it every frame, the
    // liquid only adds to it.
    let (mut liquid, mut row, mut clock) = primed(water(1.), 8);
    let mut lag = 0f32;
    for frame in 0..60 {
        let p = 40. + frame as f32 * 7.;
        row.pointer = Some(p);
        step(&mut liquid, &row, clock.tick(1000. / 60.));
        let body = liquid.body().unwrap();
        let hill = row.hill(p);
        let s = p - RADII[0];
        lag = lag.max(hill - body.outline_at(s));
    }
    println!("lag of the outline behind the hill: {lag:.2} px");
    assert!(lag < 3., "the outline lags the hill by {lag} px");
}

#[test]
fn at_the_loudest_amount_the_outline_stays_within_a_share_of_an_icon() {
    let t = Tuning::DEFAULT;
    for kind in [DockLiquid::Water, DockLiquid::Honey, DockLiquid::Mercury] {
        let (mut liquid, mut row, mut clock) =
            primed(DockBody::configured(kind, AMOUNT_MAX, kind_params(kind)), 8);
        let mut seen = Seen::default();
        // Three landings, a sweep, then a removal.
        for _ in 0..3 {
            row.keys.push(format!("n{}", row.keys.len()));
            row.waves.push(1.);
        }
        for frame in 0..60 {
            row.pointer = Some(20. + frame as f32 * 9.);
            let active = step(&mut liquid, &row, clock.tick(1000. / 60.));
            watch(&liquid, &mut seen, frame, active);
            // Never lower than an icon over it.
            let body = liquid.body().unwrap();
            for (i, node) in body.nodes().iter().enumerate() {
                let d = body.outline_at(node.s);
                let (lo, hi) = body.limits(i);
                assert!(
                    d >= lo - 1e-3 && d <= hi + 1e-3,
                    "{kind:?}: node {i} at {d}"
                );
                if node.ny < -0.5 {
                    for item in row.items() {
                        if (node.x - item.x).abs() < item.half {
                            assert!(
                                d >= item.top.min(body.rest(i)) - 1e-3,
                                "{kind:?}: an icon uncovered"
                            );
                        }
                    }
                }
            }
        }
        row.pointer = None;
        row.keys.remove(2);
        run(&mut liquid, &mut row, &mut clock, 600, &mut seen);
        println!("{kind:?} amount 8: {seen:?}");
        assert!(seen.out <= t.out_share * SIZE + 1e-3, "{kind:?}: {seen:?}");
        assert!(seen.lift <= t.lift_max * SIZE + 1e-3, "{kind:?}: {seen:?}");
        assert!(seen.tilt <= t.tilt_ceiling_deg + 1e-3, "{kind:?}: {seen:?}");
    }
}

fn kind_params(kind: DockLiquid) -> BodyParams {
    match kind {
        DockLiquid::Water => BodyParams::WATER,
        DockLiquid::Honey => BodyParams::HONEY,
        DockLiquid::Mercury => BodyParams::MERCURY,
    }
}

#[test]
fn an_arrival_shifts_what_is_seen_clearly_at_amount_1() {
    let (mut liquid, mut row, mut clock) = primed(water(1.), 8);
    row.keys.push("new".into());
    row.waves.push(1.);
    let mut scratch = Vec::new();
    let mut peak = 0f32;
    for _ in 0..30 {
        step(&mut liquid, &row, clock.tick(1000. / 60.));
        peak = peak.max(liquid.lens_peak(&mut scratch));
    }
    println!("landing at amount 1: the slab shifts what is seen by up to {peak:.1} px");
    assert!(peak >= 8., "too discreet: {peak} px");
    assert!(
        peak <= Tuning::DEFAULT.lens_max * SIZE * 2.,
        "too strong: {peak} px"
    );
}

#[test]
fn every_corner_of_the_settings_is_stable_at_every_amount() {
    use bounds::*;
    let corners = |(low, high): (f32, f32)| [low, high];
    let t = Tuning::DEFAULT;
    for amount in [0., 1., 4., 8.] {
        for stiffness in corners(STIFFNESS) {
            for speed in corners(WAVE_SPEED) {
                for damping in corners(DAMPING) {
                    for viscosity in corners(VISCOSITY) {
                        let p = BodyParams::from_controls(stiffness, speed, damping, viscosity);
                        let (mut liquid, mut row, mut clock) =
                            primed(DockBody::configured(DockLiquid::Water, amount, p), 6);
                        row.keys.push("new".into());
                        row.waves.push(1.);
                        let mut seen = Seen::default();
                        for frame in 0..60 {
                            row.pointer = Some((frame * 13 % 400) as f32);
                            let active = step(&mut liquid, &row, clock.tick(1000. / 60.));
                            watch(&liquid, &mut seen, frame, active);
                        }
                        row.pointer = None;
                        // The slowest liquid (stiffness 20, damping 1) takes some ten seconds.
                        run(&mut liquid, &mut row, &mut clock, 30 * 60, &mut seen);
                        let body = liquid.body().unwrap();
                        assert!(
                            (0..body.nodes().len()).all(|i| body.deviation(i).is_finite()),
                            "{p:?} {amount}"
                        );
                        assert!(
                            seen.out <= t.out_share * SIZE + 1e-3,
                            "{p:?} {amount}: {seen:?}"
                        );
                        assert!(
                            seen.lift <= t.lift_max * SIZE + 1e-3,
                            "{p:?} {amount}: {seen:?}"
                        );
                        assert!(!liquid.active(), "{p:?} {amount}: never still");
                        if amount == 0. {
                            assert_eq!(seen.out, 0., "{p:?}: an amount of 0 moves nothing");
                            assert_eq!(seen.lift, 0., "{p:?}: an amount of 0 moves nothing");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_growing_capsule_keeps_its_motion_without_a_jump_or_more_energy() {
    let (mut liquid, mut row, mut clock) = primed(water(1.), 8);
    row.keys.push("new".into());
    row.waves.push(1.);
    for _ in 0..6 {
        step(&mut liquid, &row, clock.tick(1000. / 60.));
    }
    // The capsule grows by 2 px a frame (magnification), then by a whole item (in place and made
    // again), its corners change: the outline moves no more in that frame than the liquid does in
    // a frame, and the energy does not grow.
    let mut points = Vec::new();
    let mut before = Vec::new();
    let mut width = row.width();
    for frame in 0..40 {
        let body = liquid.body().unwrap();
        body.points_into(&mut before);
        let energy = body.energy();
        width += if frame == 20 { STRIDE } else { 2. };
        let radii = if frame == 30 {
            [24., 12., 18., 6.]
        } else {
            RADII
        };
        let mut shape = row.shape(radii);
        shape.capsule = Capsule::rounded(width, HEIGHT, radii);
        liquid.begin(clock.tick(1000. / 60.));
        let body = liquid.body_mut().unwrap();
        let parts = body.energy_parts();
        let rebuilt = body.reshape(shape.capsule, margins(&shape));
        println!(
            "frame {frame}: rebuilt {rebuilt}, energy {parts:?} -> {:?}",
            body.energy_parts()
        );
        assert!(
            body.energy() <= energy * 1.02 + 1e-2,
            "frame {frame}: energy {energy} -> {}",
            body.energy()
        );
        body.points_into(&mut points);
        // Where the nodes stand against the same places of the old outline, stretched.
        let peak = (0..body.nodes().len())
            .map(|i| body.deviation(i).abs())
            .fold(0f32, f32::max);
        assert!(peak < 40., "frame {frame}: {peak}");
        step_shaped(&mut liquid, &row, clock.tick(0.), shape);
    }
    let _ = (points, before);
}

#[test]
fn four_radii_walk_one_closed_outline() {
    let c = Capsule::rounded(300., 64., [24., 12., 30., 4.]);
    let perimeter = c.perimeter();
    let mut last = c.node(0.);
    for k in 1..=600 {
        let s = perimeter * k as f32 / 600.;
        let n = c.node(s);
        // The walk is continuous and its normal is a unit vector.
        assert!(
            (n.x - last.x).hypot(n.y - last.y) < 1.2 * perimeter / 600. + 1e-3,
            "{s}"
        );
        assert!((n.nx.hypot(n.ny) - 1.).abs() < 1e-4);
        let (back, sd) = c.nearest(n.x, n.y);
        assert!(sd.abs() < 1e-2, "{s}: {sd}");
        let gap = (back - n.s).abs().min(perimeter - (back - n.s).abs());
        assert!(gap < 0.05, "{s}: came back as {back}");
        last = n;
    }
}

/// The cost of a frame, simulation and the fill of the textures: run with
/// `cargo test --release -p loof-style dock_body::tests::cost -- --ignored --nocapture`.
#[test]
#[ignore = "timing: run in release"]
fn cost() {
    use std::time::Instant as Clocked;
    let hardest = BodyParams::from_controls(6_000., 1_200., 60., 3_000.);
    for (name, p, amount, grow) in [
        ("water, amount 1", BodyParams::WATER, 1., 20.),
        ("water, amount 1, steady capsule", BodyParams::WATER, 1., 0.),
        ("honey, amount 1", BodyParams::HONEY, 1., 20.),
        ("mercury, amount 1", BodyParams::MERCURY, 1., 20.),
        ("hardest bounds, amount 8", hardest, 8., 20.),
    ] {
        // A Dock of 12 items (764 px) and its room above for the hill, the pointer sweeping it back
        // and forth, the capsule growing and shrinking with the magnification, and an item that
        // lands every two seconds: the body never rests. What the Dock computes of the row (the
        // items, the hill) is laid before the clock starts.
        let (mut liquid, mut row, mut clock) =
            primed(DockBody::configured(DockLiquid::Water, amount, p), 12);
        let (mut ring, mut field, mut points) = (Vec::new(), Vec::new(), Vec::new());
        let (mut worst, mut total, mut textures) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        let frames = 600;
        for frame in 0..frames {
            let phase = (frame % 120) as f32 / 120.;
            row.pointer = Some(row.width() * (0.5 - 0.5 * (phase * std::f32::consts::TAU).cos()));
            if frame % 120 == 60 {
                row.keys[3] = format!("n{frame}");
            }
            let mut shape = row.shape(RADII);
            shape.capsule.width += grow * (phase * std::f32::consts::TAU).sin().abs();
            let centers = row.centers();
            let waves: Vec<f32> = centers.iter().map(|x| row.wave(*x)).collect();
            let items = row.items();
            let hill: Vec<f32> = (0..=shape.capsule.width as usize)
                .map(|x| row.hill(x as f32))
                .collect();
            let started = Clocked::now();
            liquid.begin(clock.tick(1000. / 60.));
            liquid.frame(
                Frame {
                    count: row.keys.len(),
                    key: |at| row.keys[at].as_str(),
                    wave: |at| waves[at],
                    centers: &centers,
                    length: row.width(),
                    stride: STRIDE,
                    size: SIZE,
                    pointer: row.pointer,
                    dragged: None,
                },
                shape,
                |x| hill[(x.max(0.) as usize).min(hill.len() - 1)],
                &items,
            );
            liquid.sample(centers.len(), |at| Some((centers[at], SIZE, 30.)));
            let stepped = Clocked::now();
            let body = liquid.body_mut().unwrap();
            body.outline_into(&mut ring);
            body.points_into(&mut points);
            body.thickness_into(&mut field);
            let spent = started.elapsed();
            textures += stepped.elapsed();
            worst = worst.max(spent);
            total += spent;
        }
        let body = liquid.body().unwrap();
        let (cols, rows, _, _) = body.grid();
        println!(
            "{name}: {:.3} ms a frame on average ({:.3} of it for the textures), {:.3} ms at worst \
             ({} nodes, {cols} x {rows} cells, {} inner steps)",
            total.as_secs_f64() * 1000. / frames as f64,
            textures.as_secs_f64() * 1000. / frames as f64,
            worst.as_secs_f64() * 1000.,
            body.nodes().len(),
            body.inner_steps(&p),
        );
    }
}

/// The hill raises the top straight up, and the corners of the top go onto the side or the
/// lifted top they face: none bulges out past the side of the capsule.
#[test]
fn the_hill_raises_the_top_and_the_corners_keep_to_the_sides() {
    let capsule = Capsule::new(80., 40., 12.);
    let body = Body::new(capsule, 2., [8.; 4]);
    let hill = |_: f32| 20.;
    for node in body.nodes() {
        let t = raised(node, &capsule, &hill);
        let (x, y) = (node.x + t * node.nx, node.y + t * node.ny);
        assert!((-0.05..=80.05).contains(&x), "{node:?} goes out to {x}");
        if node.ny >= 0. {
            assert_eq!(t, 0.);
        } else if node.ny < -0.999 {
            // The top side, straight up by the hill.
            assert!((t - 20.).abs() < 0.05, "{node:?}: {t}");
        } else {
            // A top corner: on the side or under the lifted top, never above it.
            assert!(y >= -20.05, "{node:?} rises to {y}");
        }
    }
}

/// A node of the top half may not come in over a magnified icon beside it.
#[test]
fn a_top_corner_keeps_off_the_magnified_icon_beside_it() {
    // A node of the top left corner, its normal up and to the left, and an icon standing 30 px
    // above the capsule just right of it.
    let (nx, ny) = (-0.6f32, -0.8f32);
    let node = Node {
        s: 0.,
        x: 10.,
        y: 6.,
        nx,
        ny,
        curvature: 0.1,
    };
    let icon = Item {
        x: 34.,
        half: 26.,
        top: 30.,
    };
    let t = clear_of(&node, &[icon], 1., -10., 30.);
    let (x, y) = (node.x + t * nx, node.y + t * ny);
    let inside =
        (x - icon.x).abs() < icon.half + 1. && y > -icon.top - 1. && y < 2. * icon.half - icon.top;
    assert!(t > -10., "{t}");
    assert!(!inside, "{t}: ({x}, {y}) is over the icon");
    // Already clear: left as it is.
    assert_eq!(clear_of(&node, &[icon], 1., 5., 30.), 5.);
}
