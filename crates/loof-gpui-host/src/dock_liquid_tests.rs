//! The liquid the items of the Dock float on, now a liquid body, replayed on a real
//! `Dock` with the time the test supplies: ripples after an item lands, leaves, is dropped or the
//! pointer sweeps the row; what the icons read stays within its bounds; a faster or slower screen
//! makes the same water; and once it is calm the Dock asks for no frame (`advance`, which the render
//! turns into the request for the next frame, says false).

use super::sequences::{Replay, Setup, window};
use super::*;
use crate::dock_theme::LiquidSettings;
use loof_style::DockLiquid;

const NONE: Setup = Setup {
    response: false,
    unpin: false,
};

/// The style the Effect Liquid writes for `pairs` (`dock.motion.liquid.*`, without its prefix),
/// over the registry defaults: what the Dock reads, not a struct filled in by hand.
fn styled(pairs: &[(&str, &str)]) -> loof_style::Style {
    let tokens = loof_style::dock::tokens();
    let layer = loof_style::Layer {
        origin: loof_style::Origin::Effect,
        declarations: pairs
            .iter()
            .map(|(name, raw)| loof_style::Declaration {
                name: format!("--liquid-{name}"),
                raw: (*raw).to_owned(),
            })
            .collect(),
    };
    let style = loof_style::resolve(tokens, &[loof_style::derive::registry_layer(tokens), layer]);
    assert!(style.issues.is_empty(), "{:#?}", style.issues);
    style
}

/// What the Effect gives for a character alone, the physics being the character's own.
fn settings_of(kind: DockLiquid) -> LiquidSettings {
    let name = match kind {
        DockLiquid::Water => "water",
        DockLiquid::Honey => "honey",
        DockLiquid::Mercury => "mercury",
    };
    let params = kind.params();
    let style = styled(&[
        ("enabled", "1"),
        ("character", name),
        ("stiffness", &params.stiffness.to_string()),
        ("wave-speed", &params.wave_speed().to_string()),
        ("damping", &params.damping.to_string()),
        ("viscosity", &params.smoothing.to_string()),
    ]);
    crate::dock_theme::liquid(&style).expect("the Effect is on")
}

/// A settled Dock with « a », « b » and « p » pinned, « y » open, on the liquid `kind`; its capsule
/// stands 40 px under the top of its window, like a painted one (a lift needs the room above).
fn floating(kind: DockLiquid) -> Replay {
    let mut replay = Replay::new(
        NONE,
        &["a", "b", "p"],
        vec![window(1, "a"), window(2, "b"), window(3, "y")],
    );
    replay.dock.apply_liquid(Some(settings_of(kind)));
    *replay.dock.capsule.borrow_mut() = Some(gpui::Bounds::new(
        gpui::point(gpui::px(0.), gpui::px(40.)),
        gpui::size(gpui::px(800.), gpui::px(60.)),
    ));
    replay.run(2_000);
    replay.mark();
    replay
}

/// How far the outline of the body stands from its rest shape this frame: the most inward
/// (negative) and the most outward, px.
fn swing(dock: &Dock) -> (f32, f32) {
    let Some(body) = dock.liquid.as_ref().and_then(|liquid| liquid.body()) else {
        return (0., 0.);
    };
    (0..body.nodes().len()).fold((0f32, 0f32), |(low, high), i| {
        let e = body.outline_at(body.nodes()[i].s) - body.rest(i);
        (low.min(e), high.max(e))
    })
}

/// The deviation of the outline from its rest shape at arc length `s` of the body, px.
fn swing_at(dock: &Dock, s: f32) -> f32 {
    let body = dock
        .liquid
        .as_ref()
        .and_then(|liquid| liquid.body())
        .expect("a body");
    let n = body.nodes().len();
    let i = ((s / body.spacing()).round() as usize) % n;
    body.outline_at(body.nodes()[i].s) - body.rest(i)
}

/// The most an icon of this Dock may be lifted and sunk by the liquid, px.
fn lift_bounds(dock: &Dock) -> (f32, f32) {
    let tuning = loof_style::dock_body::Tuning::DEFAULT;
    let size = dock.theme.size();
    (
        tuning.lift_max * size + 1e-3,
        -tuning.lift_min * size - 1e-3,
    )
}

/// What each item reads at this frame: (lift, tilt in degrees).
fn reads(dock: &Dock) -> Vec<(f32, f32)> {
    (0..dock.apps.len()).map(|at| dock.floating(at)).collect()
}

/// What the run saw of the icons.
#[derive(Default, Debug)]
struct Seen {
    peak: f32,
    lowest: f32,
    tilt: f32,
    /// The last frame, in ms, at which the Dock asked for another one.
    asked_until: u64,
}

impl Seen {
    fn note(&mut self, dock: &Dock) {
        for (lift, tilt) in reads(dock) {
            self.peak = self.peak.max(lift);
            self.lowest = self.lowest.min(lift);
            self.tilt = self.tilt.max(tilt.abs());
        }
    }
}

/// Frames every `period_ms` from `from` to `to` (ms of the replay); `each` sets what the pointer or
/// the gesture does at the frame `ms`. The last `advance` is what the render turns into the request
/// for the next frame.
fn frames(
    replay: &mut Replay,
    from: u64,
    to: u64,
    period_ms: f64,
    mut each: impl FnMut(&mut Replay, u64),
) -> Seen {
    let mut seen = Seen::default();
    let mut t = from as f64;
    while t < to as f64 {
        t += period_ms;
        let ms = t.round() as u64;
        each(replay, ms);
        let now = replay.at(ms);
        replay.dock.follow_focus(now);
        if replay.dock.advance(now) {
            seen.asked_until = ms;
        }
        seen.note(&replay.dock);
    }
    seen
}

fn calm(replay: &mut Replay, from: u64) -> Seen {
    frames(replay, from, from + 5_000, 1000. / 60., |_, _| {})
}

#[test]
fn without_the_effect_the_dock_has_no_liquid_and_nothing_floats() {
    // The registry's own defaults: the Effect is not applied.
    assert_eq!(crate::dock_theme::liquid(&styled(&[])), None);
    let mut dock = super::tests::test_dock();
    assert!(dock.liquid.is_none());
    dock.restyle(&styled(&[]), true, Instant::now());
    assert!(dock.liquid.is_none());
    dock.sync(vec![super::tests::entry("a", true, 1)]);
    for at in 0..dock.apps.len() {
        assert_eq!(dock.floating(at), (0., 0.));
    }
    assert!(!dock.advance_body(Instant::now()));
}

#[test]
fn at_rest_the_liquid_asks_for_no_frame() {
    for kind in [DockLiquid::Water, DockLiquid::Honey, DockLiquid::Mercury] {
        let mut replay = floating(kind);
        let seen = frames(&mut replay, 2_000, 4_000, 1000. / 60., |_, _| {});
        assert_eq!(seen.asked_until, 0, "{kind:?}: a frame asked for at rest");
        assert!(!replay.dock.liquid.as_ref().unwrap().active());
        assert!(reads(&replay.dock).iter().all(|read| *read == (0., 0.)));
    }
}

#[test]
fn an_item_that_lands_ripples_and_the_water_calms() {
    for kind in [DockLiquid::Water, DockLiquid::Honey, DockLiquid::Mercury] {
        let mut replay = floating(kind);
        replay.open(window(4, "z"));
        let seen = frames(&mut replay, 2_000, 6_000, 1000. / 60., |_, _| {});
        // A landing dips the slab: the icons sink, then (a thin liquid) bob back up.
        assert!(
            seen.peak.max(-seen.lowest) > 0.3,
            "{kind:?}: ripples ({seen:?})"
        );
        let (most, least) = lift_bounds(&replay.dock);
        assert!(seen.peak <= most, "{kind:?}: {seen:?}");
        assert!(seen.lowest >= least, "{kind:?}: {seen:?}");
        assert!(seen.tilt <= 6. + 1e-3, "{kind:?}: {seen:?}");
        let rested = seen.asked_until;
        assert!(rested < 5_500, "{kind:?}: still asking at {rested} ms");
        assert!(!replay.dock.liquid.as_ref().unwrap().active(), "{kind:?}");
        assert!(reads(&replay.dock).iter().all(|read| *read == (0., 0.)));
    }
}

#[test]
fn while_the_water_moves_the_dock_asks_for_frames() {
    let mut replay = floating(DockLiquid::Water);
    replay.open(window(4, "z"));
    // Past what the arrival of the icon itself plays (its place opens in a few hundred ms), only
    // the water still moves: every frame it moves is asked for.
    let mut moving = 0;
    let mut t = 2_000.;
    while t < 6_000. {
        t += 1000. / 60.;
        let now = replay.at(t as u64);
        let asked = replay.dock.advance(now);
        let active = replay.dock.liquid.as_ref().unwrap().active();
        assert!(asked || !active, "active water without a frame at {t} ms");
        moving += usize::from(active);
    }
    assert!(moving > 30, "the water moved for {moving} frames");
}

#[test]
fn an_item_that_leaves_hollows_the_water_and_it_calms() {
    let mut replay = floating(DockLiquid::Water);
    replay.close(3);
    let (mut deepest, mut seen) = (0f32, Seen::default());
    let mut t = 2_000.;
    while t < 7_000. {
        t += 1000. / 60.;
        let now = replay.at(t as u64);
        replay.dock.advance(now);
        deepest = deepest.min(swing(&replay.dock).0);
        seen.note(&replay.dock);
    }
    assert!(deepest < -0.8, "a trough ({deepest})");
    let (most, least) = lift_bounds(&replay.dock);
    assert!(seen.lowest >= least && seen.peak <= most, "{seen:?}");
    assert!(!replay.dock.liquid.as_ref().unwrap().active());
}

/// The pointer over the row at `x` px from the left of its content.
fn point(replay: &mut Replay, x: f32) {
    let left = replay.dock.content_left();
    replay.dock.pointer = Some(left + x);
    replay.dock.over_capsule = true;
}

fn sweep(replay: &mut Replay, hz: f64) -> Seen {
    // 400 px in half a second along the row, from 20 px.
    let from = 3_000;
    let seen = frames(replay, from, from + 500, 1000. / hz, |replay, ms| {
        point(replay, 20. + 400. * (ms - from) as f32 / 500.);
    });
    replay.dock.pointer = None;
    replay.dock.over_capsule = false;
    seen
}

#[test]
fn a_sweep_of_the_pointer_ripples_within_bounds_and_calms() {
    for kind in [DockLiquid::Water, DockLiquid::Honey, DockLiquid::Mercury] {
        let mut replay = floating(kind);
        replay.dock.pointer = None;
        let seen = sweep(&mut replay, 60.);
        assert!(seen.peak > 0.4, "{kind:?}: {seen:?}");
        let (most, least) = lift_bounds(&replay.dock);
        assert!(
            seen.peak <= most && seen.lowest >= least && seen.tilt <= 6. + 1e-3,
            "{kind:?}: {seen:?}"
        );
        let end = calm(&mut replay, 3_500);
        assert!(end.asked_until < 3_500 + 4_500, "{kind:?}: {end:?}");
        assert!(!replay.dock.liquid.as_ref().unwrap().active());
    }
}

#[test]
fn a_drop_splashes_in_the_slot_then_calms() {
    let mut replay = floating(DockLiquid::Water);
    let centers = replay.dock.centers();
    let mut drag = Drag::new(0, 0.);
    drag.target_dx = 0.;
    replay.dock.drag = Some(drag);
    // Dragged one slot along, then let go.
    let stride = replay.dock.theme.stride();
    let mut released = false;
    let mut t = 2_000.;
    let (mut splash, mut seen) = (0f32, Seen::default());
    while t < 8_000. {
        t += 1000. / 60.;
        let now = replay.at(t as u64);
        if let Some(drag) = &mut replay.dock.drag {
            if t < 2_400. {
                drag.target_dx = stride * (t as f32 - 2_000.) / 400.;
            } else if !released {
                released = true;
                let current = drag.current;
                drag.release_to(centers[current] - centers[drag.from]);
            }
        }
        replay.dock.advance(now);
        if released && replay.dock.drag.is_none() {
            let (low, high) = swing(&replay.dock);
            splash = splash.max(high).max(-low);
        }
        seen.note(&replay.dock);
    }
    assert!(replay.dock.drag.is_none(), "the drop settled");
    assert!(splash > 0.5, "the drop splashed ({splash})");
    let (most, least) = lift_bounds(&replay.dock);
    assert!(
        seen.peak <= most && seen.lowest >= least && seen.tilt <= 6. + 1e-3,
        "{seen:?}"
    );
    assert!(!replay.dock.liquid.as_ref().unwrap().active());
}

#[test]
fn a_faster_or_slower_screen_makes_the_same_water() {
    let heights = |hz: f64| {
        let mut replay = floating(DockLiquid::Water);
        sweep(&mut replay, hz);
        // 0.4 s after the pointer left, whatever the rhythm of the frames.
        frames(&mut replay, 3_500, 3_900, 1000. / hz, |_, _| {});
        [60., 140., 220., 300.].map(|s| swing_at(&replay.dock, s))
    };
    let (a, b, c) = (heights(60.), heights(144.), heights(30.));
    for at in 0..a.len() {
        assert!((a[at] - b[at]).abs() < 0.6, "60/144 at {at}: {a:?} {b:?}");
        assert!((a[at] - c[at]).abs() < 0.8, "60/30 at {at}: {a:?} {c:?}");
    }
}

#[test]
fn an_icon_tilts_toward_the_rising_water_on_every_edge() {
    // Water rising toward the end of the row: the end of the icon that is further along the row is
    // further from the screen edge.
    for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
        let centre = (100., 100.);
        let along = if edge.lateral() { (0., 1.) } else { (1., 0.) };
        let away = crate::dock_launch::away_from_edge(edge, 1.);
        let m = item_transform(centre, 1., 6. * tilt_sign(edge));
        let at = |s: f32| {
            let (x, y) = (centre.0 + along.0 * s, centre.1 + along.1 * s);
            let [[a, b], [c, d]] = m.rotation_scale;
            let [tx, ty] = m.translation;
            (a * x + b * y + tx, c * x + d * y + ty)
        };
        let height = |p: (f32, f32)| (p.0 - centre.0) * away.0 + (p.1 - centre.1) * away.1;
        assert!(
            height(at(20.)) > height(at(-20.)) + 3.,
            "{edge:?}: {} vs {}",
            height(at(20.)),
            height(at(-20.))
        );
    }
}

#[test]
fn the_indicators_over_an_icon_go_with_its_lift_and_the_band_stays() {
    assert_eq!(follow_lift(-4., 3.), -7.);
    assert_eq!(follow_lift(-8., 3.), -11.);
    // In the band between the icon and the screen edge too: it goes with the icon.
    assert_eq!(follow_lift(2., 3.), -1.);
    assert_eq!(follow_lift(-4., 0.), -4.);
}

#[test]
fn an_icon_with_no_room_above_does_not_rise() {
    let mut replay = floating(DockLiquid::Water);
    *replay.dock.capsule.borrow_mut() = Some(gpui::Bounds::new(
        gpui::point(gpui::px(0.), gpui::px(0.)),
        gpui::size(gpui::px(800.), gpui::px(60.)),
    ));
    replay.open(window(4, "z"));
    let seen = frames(&mut replay, 2_000, 4_000, 1000. / 60., |_, _| {});
    assert!(seen.peak <= 1e-3, "no headroom, no lift ({seen:?})");
    assert!(seen.lowest >= -2.);
}

/// One run of the drag spring: the pose each frame, `hz` frames a second, timed or not.
fn spring(hz: f32, timed: bool, secs: f32) -> Vec<(f32, f32, f32)> {
    let organic = Organic::default();
    let centers = [0., 44., 88., 132.];
    let mut drag = Drag::new(0, 100.);
    drag.target_dx = 90.;
    let frames = (secs * hz).round() as usize;
    let release = (0.5 * hz).round() as usize;
    (0..frames)
        .map(|k| {
            if k == release {
                drag.release_to(centers[2] - centers[0]);
            }
            let dt = timed.then_some(1. / hz);
            let (pose, _) = drag.step_in(&organic, 44., &centers, dt);
            (pose.dx, pose.tilt_deg, pose.scale)
        })
        .collect()
}

#[test]
fn the_timed_drag_spring_matches_the_frame_spring_at_60_hz() {
    let old = spring(60., false, 1.5);
    let new = spring(60., true, 1.5);
    let mut worst = (0f32, 0f32, 0f32);
    for (a, b) in old.iter().zip(&new) {
        worst.0 = worst.0.max((a.0 - b.0).abs());
        worst.1 = worst.1.max((a.1 - b.1).abs());
        worst.2 = worst.2.max((a.2 - b.2).abs());
    }
    assert!(worst.0 < 0.02, "position differs by {} px", worst.0);
    assert!(worst.1 < 0.02, "tilt differs by {} deg", worst.1);
    assert!(worst.2 < 1e-4, "scale differs by {}", worst.2);
}

#[test]
fn the_timed_drag_spring_is_the_same_at_30_60_and_144_hz() {
    // The pose at 1/3 s (the grab is still rising), at 2/3 s (released, on its way to the hole) and
    // at 1.5 s: instants every screen reaches on a frame.
    let at = |hz: f32, secs: f32| {
        let run = spring(hz, true, 1.5);
        run[(secs * hz).round() as usize - 1]
    };
    for secs in [1. / 3., 2. / 3., 1.5] {
        let (a, b, c) = (at(60., secs), at(144., secs), at(30., secs));
        for (name, other) in [("144", b), ("30", c)] {
            assert!(
                (a.0 - other.0).abs() < 0.05,
                "{secs}s 60/{name}: {a:?} {other:?}"
            );
            assert!(
                (a.1 - other.1).abs() < 0.1,
                "{secs}s tilt 60/{name}: {a:?} {other:?}"
            );
            assert!(
                (a.2 - other.2).abs() < 0.02,
                "{secs}s scale 60/{name}: {a:?} {other:?}"
            );
        }
    }
    // The old step, for the record, is not: it ran a frame at a time.
    let (a, b) = (spring(60., false, 1.5), spring(144., false, 1.5));
    assert!(
        (a[17].0 - b[42].0).abs() > 1.,
        "the per-frame spring depends on the rhythm"
    );
}

/// The buttons of the Modules stand in the same water as the icons (owner's review: the
/// Volume button followed the wave, not the liquid): a button floats, and so does a line, which
/// the wave leaves at its size (owner's review: lines and indicators stood still).
#[test]
fn the_buttons_and_the_lines_of_the_modules_float_with_the_icons() {
    let config = serde_json::json!({
        "center": [
            { "type": "system_menu", "options": {} },
            { "type": "separator", "options": {} },
            { "type": "applications", "options": {} },
            { "type": "start", "options": { "design": "gloofy" } },
        ],
    });
    let mut replay = floating(DockLiquid::Water);
    replay.dock.configure(&config, true);
    replay.dock.width = 1_000.;
    replay.run(4_000);
    let places = replay.dock.module_centers();
    assert!(places[0].is_some() && places[1].is_none() && places[2].is_some());
    assert_eq!(replay.dock.floating_module(0), (0., 0.), "calm water");

    // An application lands beside the Start button: the water moves under the buttons too.
    replay.open(window(4, "z"));
    let (mut menu, mut line, mut start) = (0f32, 0f32, 0f32);
    let seen = frames(&mut replay, 4_000, 8_000, 1000. / 60., |replay, _| {
        let read = |slot| {
            let (lift, tilt): (f32, f32) = replay.dock.floating_module(slot);
            lift.abs().max(tilt.abs())
        };
        menu = menu.max(read(0));
        line = line.max(read(1));
        start = start.max(read(2));
    });
    assert!(seen.peak > 0.3, "the icons float ({seen:?})");
    assert!(start > 0.3, "the Start button floats ({start})");
    assert!(
        menu > 0.01,
        "the far button feels what is left of the ripple ({menu})"
    );
    assert!(line > 0.01, "a line floats between them ({line})");
    // And they come to rest with the water.
    let end = calm(&mut replay, 8_000);
    assert_eq!(replay.dock.floating_module(2), (0., 0.));
    assert_eq!(replay.dock.floating_module(1), (0., 0.));
    assert!(end.asked_until < 8_000 + 4_500, "{end:?}");
}

#[test]
fn the_dock_reads_the_character_the_amount_and_the_physics_of_the_effect() {
    let read = |pairs: &[(&str, &str)]| crate::dock_theme::liquid(&styled(pairs));
    // Applied with nothing else said: the Effect's own defaults, which are the water's.
    let applied = read(&[("enabled", "1")]).expect("applied");
    assert_eq!(applied.character, DockLiquid::Water);
    assert_eq!(applied.amount, 1.);
    let water = loof_style::fluid::SurfaceParams::WATER;
    assert_eq!(applied.physics.stiffness, water.stiffness);
    assert_eq!(applied.physics.damping, water.damping);
    assert_eq!(applied.physics.smoothing, water.smoothing);
    assert!((applied.physics.tension - water.tension).abs() < 1.);
    // Each setting is read on its own.
    let honey = read(&[("enabled", "1"), ("character", "honey")]).expect("applied");
    assert_eq!(honey.character, DockLiquid::Honey);
    assert_eq!(
        honey.physics.stiffness, water.stiffness,
        "the physics is its own setting"
    );
    assert_eq!(
        read(&[("enabled", "1"), ("character", "mercury")])
            .unwrap()
            .character,
        DockLiquid::Mercury
    );
    assert_eq!(
        read(&[("enabled", "1"), ("amount", "2.5")]).unwrap().amount,
        2.5
    );
    let custom = read(&[
        ("enabled", "1"),
        ("stiffness", "900"),
        ("wave-speed", "500"),
        ("damping", "12"),
        ("viscosity", "40"),
    ])
    .unwrap()
    .physics;
    assert_eq!(
        (custom.stiffness, custom.damping, custom.smoothing),
        (900., 12., 40.)
    );
    assert!((custom.tension - 250_000.).abs() < 1.);
    // Off, whatever the rest says.
    assert_eq!(read(&[("character", "honey"), ("amount", "3")]), None);
}

#[test]
fn what_the_settings_hold_is_inside_the_bounds_of_the_registry_and_of_the_surface() {
    use loof_style::fluid::bounds;
    let registry = loof_registry::Registry;
    for (id, (low, high)) in [
        ("dock.motion.liquid.stiffness", bounds::STIFFNESS),
        ("dock.motion.liquid.wave-speed", bounds::WAVE_SPEED),
        ("dock.motion.liquid.damping", bounds::DAMPING),
        ("dock.motion.liquid.viscosity", bounds::VISCOSITY),
        ("effects.liquid.stiffness", bounds::STIFFNESS),
        ("effects.liquid.wave-speed", bounds::WAVE_SPEED),
        ("effects.liquid.damping", bounds::DAMPING),
        ("effects.liquid.viscosity", bounds::VISCOSITY),
    ] {
        let param = registry.param(id).expect(id);
        assert_eq!(param.min, Some(f64::from(low)), "{id}");
        assert_eq!(param.max, Some(f64::from(high)), "{id}");
    }
    for id in ["dock.motion.liquid.amount", "effects.liquid.amount"] {
        let param = registry.param(id).expect(id);
        assert_eq!(
            param.max,
            Some(f64::from(loof_style::liquid::AMOUNT_MAX)),
            "{id}"
        );
    }
    // Past them, the Dock holds the water in them: a wild value is never a wild Dock.
    let wild = crate::dock_theme::liquid(&styled(&[
        ("enabled", "1"),
        ("amount", "99"),
        ("stiffness", "1e9"),
        ("wave-speed", "1e9"),
        ("damping", "-5"),
        ("viscosity", "1e9"),
    ]))
    .unwrap();
    assert_eq!(wild.amount, 8.);
    assert_eq!(wild.physics.stiffness, bounds::STIFFNESS.1);
    assert_eq!(wild.physics.wave_speed(), bounds::WAVE_SPEED.1);
    assert_eq!(wild.physics.damping, bounds::DAMPING.0);
    assert_eq!(wild.physics.smoothing, bounds::VISCOSITY.1);
}

/// A landing and a sweep on a Dock whose liquid is made of `pairs`: the most an icon read, and
/// whether the water calmed.
fn thrash(pairs: &[(&str, &str)]) -> (f32, f32, bool) {
    let settings = crate::dock_theme::liquid(&styled(pairs)).expect("applied");
    let mut replay = floating(DockLiquid::Water);
    replay.dock.apply_liquid(Some(settings));
    replay.open(window(4, "z"));
    let mut seen = frames(&mut replay, 2_000, 4_000, 1000. / 60., |replay, ms| {
        replay.dock.pointer = Some(replay.dock.content_left() + (ms % 500) as f32);
        replay.dock.over_capsule = true;
    });
    replay.dock.pointer = None;
    replay.dock.over_capsule = false;
    // The slowest water (a stiffness of 20 and a damping of 1) takes some ten seconds to calm. The
    // run stops one second after the Dock last asked for a frame.
    let mut end = Seen::default();
    let mut from = 4_000;
    while from < 40_000 && from < end.asked_until.max(4_000) + 1_000 + 500 {
        let part = frames(&mut replay, from, from + 500, 1000. / 60., |_, _| {});
        end.asked_until = end.asked_until.max(part.asked_until);
        seen.peak = seen.peak.max(part.peak);
        seen.lowest = seen.lowest.min(part.lowest);
        seen.tilt = seen.tilt.max(part.tilt);
        from += 500;
    }
    seen.note(&replay.dock);
    let finite = reads(&replay.dock)
        .iter()
        .all(|(lift, tilt)| lift.is_finite() && tilt.is_finite());
    let liquid = replay.dock.liquid.as_ref().expect("applied");
    (
        seen.peak.max(-seen.lowest),
        seen.tilt,
        finite && !liquid.active() && end.asked_until < 30_000,
    )
}

#[test]
fn the_water_is_stable_at_every_bound_of_the_settings() {
    let corners = [
        ("stiffness", ["20", "6000"]),
        ("wave-speed", ["50", "1200"]),
        ("damping", ["1", "60"]),
        ("viscosity", ["0", "3000"]),
    ];
    for amount in ["0", "4", "8"] {
        for mask in 0..16u32 {
            let mut pairs = vec![("enabled", "1"), ("amount", amount)];
            for (bit, (name, values)) in corners.iter().enumerate() {
                pairs.push((name, values[((mask >> bit) & 1) as usize]));
            }
            let (peak, tilt, calmed) = thrash(&pairs);
            // The icons read within the bounds of the lift (a share of their size, whatever the
            // amount) and of the tilt, opened by the amount up to 18 degrees.
            let reach = amount.parse::<f32>().unwrap().max(1.);
            let most = 0.16 * super::tests::test_dock().theme.size() + 1e-3;
            assert!(peak <= most, "{pairs:?}: lift {peak}");
            assert!(
                tilt <= (6. * reach).min(18.) + 1e-3,
                "{pairs:?}: tilt {tilt}"
            );
            assert!(calmed, "{pairs:?}: the water did not calm");
        }
    }
}

#[test]
fn a_change_of_the_settings_applies_to_the_running_dock_without_a_restart() {
    let mut replay = floating(DockLiquid::Water);
    let now = replay.at(2_100);
    let dock = &mut replay.dock;
    dock.liquid = None;
    // The Effect is applied: the Dock has its liquid at once, and its body with the next frame.
    dock.restyle(&styled(&[("enabled", "1")]), true, now);
    let liquid = dock.liquid.as_ref().expect("the Effect was applied");
    assert_eq!(liquid.made_of().0, DockLiquid::Water);
    dock.advance(now);
    assert!(dock.liquid.as_ref().unwrap().body().is_some(), "a body");
    // The character, the amount and the physics change under the water that moves: it goes on.
    dock.liquid.as_mut().unwrap().land(120., 60.);
    assert!(dock.liquid.as_ref().unwrap().active());
    dock.restyle(
        &styled(&[
            ("enabled", "1"),
            ("character", "honey"),
            ("amount", "2"),
            ("damping", "30"),
        ]),
        true,
        now,
    );
    let (kind, amount, physics) = dock.liquid.as_ref().expect("still there").made_of();
    assert_eq!(
        (kind, amount, physics.damping),
        (DockLiquid::Honey, 2., 30.)
    );
    assert!(
        dock.liquid.as_ref().unwrap().active(),
        "the water was not reset"
    );
    // The Effect is removed: the Dock moves as it always did.
    dock.restyle(&styled(&[]), true, now);
    assert!(dock.liquid.is_none());
    assert_eq!(dock.floating(0), (0., 0.));
}

/// Highlights, read from `--liquid-highlights`, reaches the body of the Dock as the share of
/// the glint of the glass, live, without resetting the water that moves; the shift and the bend do not
/// change.
#[test]
fn the_highlights_of_the_settings_reach_the_glint_of_the_body_of_the_dock() {
    let full = loof_style::dock_body::Tuning::DEFAULT.optics;
    let glint_of = |dock: &Dock| dock.liquid.as_ref().expect("a liquid").optics();
    let mut replay = floating(DockLiquid::Water);
    let now = replay.at(2_100);
    let dock = &mut replay.dock;
    // Nothing set: the default of the registry, 0.4 of the glint.
    dock.restyle(&styled(&[("enabled", "1")]), true, now);
    assert_eq!(
        crate::dock_theme::liquid(&styled(&[("enabled", "1")]))
            .unwrap()
            .highlights,
        0.4
    );
    assert!((glint_of(dock)[2] - full[2] * 0.4).abs() < 1e-5);
    dock.liquid.as_mut().unwrap().land(120., 60.);
    assert!(dock.liquid.as_ref().unwrap().active());
    // Set by the Effect, the water that moves goes on moving.
    dock.restyle(
        &styled(&[("enabled", "1"), ("highlights", "0.75")]),
        true,
        now,
    );
    let optics = glint_of(dock);
    assert!((optics[2] - full[2] * 0.75).abs() < 1e-5, "{optics:?}");
    assert_eq!((optics[0], optics[1]), (full[0], full[1]));
    assert!(
        dock.liquid.as_ref().unwrap().active(),
        "the water was not reset"
    );
    // 1 is the whole glint, 0 none; past them it is held.
    dock.restyle(&styled(&[("enabled", "1"), ("highlights", "1")]), true, now);
    assert_eq!(glint_of(dock)[2], full[2]);
    dock.restyle(&styled(&[("enabled", "1"), ("highlights", "0")]), true, now);
    assert_eq!(glint_of(dock)[2], 0.);
    dock.restyle(&styled(&[("enabled", "1"), ("highlights", "9")]), true, now);
    assert_eq!(glint_of(dock)[2], full[2]);
    // The registry holds it from 0 to 1.
    for id in ["dock.motion.liquid.highlights", "effects.liquid.highlights"] {
        let param = loof_registry::Registry.param(id).expect(id);
        assert_eq!((param.min, param.max), (Some(0.), Some(1.)), "{id}");
    }
}

#[test]
fn a_louder_amount_lifts_the_icons_higher_and_the_character_changes_how_far() {
    // The lift is capped at a share of the icon's size (the loudest amount never throws an
    // icon about), so a louder amount shows in the tilt, whose bound it opens.
    let read = |pairs: &[(&str, &str)]| {
        let mut all = vec![("enabled", "1")];
        all.extend_from_slice(pairs);
        let (peak, tilt, _) = thrash(&all);
        (peak, tilt)
    };
    let one = read(&[]);
    let two = read(&[("amount", "2")]);
    let none = read(&[("amount", "0")]);
    assert!(
        none.0 < 1e-3,
        "an amount of 0 keeps the icons still ({none:?})"
    );
    assert!(
        two.0 >= one.0,
        "an amount of 2 lifts as far or further ({two:?} against {one:?})"
    );
    assert!(
        two.1 > one.1 * 1.5,
        "an amount of 2 tilts further ({two:?} against {one:?})"
    );
    let honey = read(&[("character", "honey")]);
    assert!(
        honey.0 >= one.0,
        "honey is read at least as strong as water ({honey:?} against {one:?})"
    );
}
