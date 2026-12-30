use super::*;
use crate::popup_motion::{Motion, enter_pose, entry_progress, exit_pose};
use crate::resolve::{Declaration, Layer, Origin};
use crate::{PopupEasing, PopupMotion};

/// The style of the Effect Liquid alone, as the core writes it on the PopupHost: its own names,
/// the three flags, and the Dock's names beside them, which a popup does not read.
fn liquid_style(changes: &[(&str, &str)]) -> Style {
    let defaults = [
        ("--gloof-effect-liquid-character", "water"),
        ("--gloof-effect-liquid-amount", "1"),
        ("--gloof-effect-liquid-stiffness", "280"),
        ("--gloof-effect-liquid-wave-speed", "380"),
        ("--gloof-effect-liquid-damping", "7"),
        ("--gloof-effect-liquid-viscosity", "300"),
        ("--gloof-effect-liquid-highlights", "0.4"),
        ("--gloof-effect-liquid-wake-strength", "1"),
        ("--gloof-effect-liquid-wake-width", "1"),
        ("--gloof-effect-liquid-flyout", "1"),
        ("--gloof-effect-liquid-panel", "0"),
        ("--gloof-effect-liquid-overlay", "1"),
        ("--liquid-enabled", "1"),
    ];
    let declarations = defaults
        .iter()
        .map(|(name, default)| Declaration {
            name: (*name).to_owned(),
            raw: changes
                .iter()
                .find(|(changed, _)| name.ends_with(changed))
                .map_or(*default, |(_, value)| *value)
                .to_owned(),
        })
        .collect();
    let layer = Layer {
        origin: Origin::Effect,
        declarations,
    };
    crate::resolve(popup::liquid_tokens(), &[layer])
}

#[test]
fn the_liquid_is_read_for_the_popups_it_makes_liquid_and_ignores_the_docks_names() {
    let style = liquid_style(&[]);
    assert!(style.issues.is_empty(), "{:#?}", style.issues);
    assert_eq!(
        PopupLiquid::from_style(&style, PresentationKind::Flyout),
        Some(PopupLiquid::preset(DockLiquid::Water, 1.))
    );
    assert_eq!(
        PopupLiquid::from_style(&style, PresentationKind::Panel),
        None
    );
    assert!(PopupLiquid::from_style(&style, PresentationKind::Overlay).is_some());
    let honey = liquid_style(&[
        ("character", "honey"),
        ("amount", "2.5"),
        ("damping", "30"),
        ("wave-speed", "200"),
        ("viscosity", "1500"),
    ]);
    let read = PopupLiquid::from_style(&honey, PresentationKind::Flyout).unwrap();
    assert_eq!(
        (read.character, read.amount, read.params.damping),
        (DockLiquid::Honey, 2.5, 30.)
    );
    assert_eq!(read.params.wave_speed(), 200.);
    assert_eq!(read.params.viscosity, 1500.);
    // The wake, held within its bounds.
    let wake = liquid_style(&[("wake-strength", "2.5"), ("wake-width", "9")]);
    let read = PopupLiquid::from_style(&wake, PresentationKind::Flyout).unwrap();
    assert_eq!((read.wake_strength, read.wake_width), (2.5, 3.));
    // Inactive: nothing is declared.
    let inactive = crate::resolve(popup::liquid_tokens(), &[]);
    for kind in PresentationKind::ALL {
        assert_eq!(PopupLiquid::from_style(&inactive, kind), None);
    }
    // The presets are the Dock's bodies.
    assert_eq!(
        PopupLiquid::preset(DockLiquid::Water, 1.).params,
        BodyParams::WATER
    );
    assert!(!PopupLiquid::preset(DockLiquid::Water, 0.).moves());
}

/// The Highlights setting is the share of the glint of the glass a popup body gives: 0 none,
/// 1 the whole glint of the Dock's optics (2.5); the shift and the bend do not change.
#[test]
fn the_highlights_scale_only_the_glint_of_the_popup_body() {
    let whole = Tuning::DEFAULT.optics;
    let read = |value: &str| {
        let style = liquid_style(&[("highlights", value)]);
        PopupLiquid::from_style(&style, PresentationKind::Flyout).unwrap()
    };
    let optics = |liquid: PopupLiquid| {
        PopupBody::new(&liquid, FLYOUT, [8.; 4], [6.; 4])
            .expect("moves")
            .optics()
    };
    let default = optics(read("0.4"));
    assert!((default[2] - whole[2] * 0.4).abs() < 1e-5);
    assert_eq!(read("0.4"), PopupLiquid::preset(DockLiquid::Water, 1.));
    assert_eq!(optics(read("0"))[2], 0.);
    assert_eq!(optics(read("1"))[2], whole[2]);
    assert_eq!(optics(read("1"))[2], 2.5);
    for at in [0, 1] {
        assert_eq!(optics(read("0"))[at], whole[at]);
    }
    // Held within 0 to 1.
    assert_eq!(read("7").highlights, 1.);
    assert_eq!(read("-3").highlights, 0.);
}

const FLYOUT: (f32, f32) = (360., 480.);
const PANEL: (f32, f32) = (1200., 800.);

/// The bounds stated in the report.
#[test]
fn the_bound_follows_the_radius_and_never_a_large_share_of_the_popup() {
    let t = Tuning::DEFAULT;
    let cap = |size, radius| PopupBody::cap(&t, size, [radius; 4]);
    assert_eq!(cap(FLYOUT, 8.), 4.);
    assert_eq!(cap(FLYOUT, 16.), 6.);
    assert_eq!(cap(FLYOUT, 2.), 2.);
    assert_eq!(cap(PANEL, 12.), 6.);
    assert_eq!(cap(PANEL, 40.), 6.);
    // A small menu: a share of its shorter side.
    assert_eq!(cap((200., 120.), 8.), 3.);
    assert_eq!(PopupBody::window_margin(&t, FLYOUT, [8.; 4]), 6.);
    assert_eq!(PopupBody::window_margin(&t, PANEL, [12.; 4]), 8.);
}

/// The Spring preset of Popup motion from a trigger under the popup, as the stage plays it.
fn spring() -> Motion {
    Motion {
        distance: 32.,
        enter_bounce: 3.5,
        enter_ms: 360.,
        enter_easing: PopupEasing::Emphasized,
        enter_scale: 0.92,
        ..Motion::DEFAULT
    }
}

fn entrance(motion: Motion, shift: (f32, f32)) -> impl Fn(f32) -> Pose {
    // The slide is the motion's: one that does not travel starts in place.
    let shift = if motion.distance > 0. {
        shift
    } else {
        (0., 0.)
    };
    move |t: f32| enter_pose(&motion, entry_progress(t * 1_000., motion.enter_ms), shift)
}

/// The body of a flyout at its usual room, entered by `motion` from its bottom middle, run at
/// `hz` until `until` s: the peak swing seen, and when it came to rest (`None`: not yet).
fn run(
    liquid: PopupLiquid,
    size: (f32, f32),
    motion: Motion,
    hz: f32,
    until: f32,
) -> (PopupBody, f32, Option<f32>) {
    let mut popup = PopupBody::new(&liquid, size, [8.; 4], [6.; 4]).expect("moves");
    let pivot = (size.0 / 2., size.1 + 20.);
    let shift = (0., 32.);
    let pose = entrance(motion, shift);
    popup.enter(pivot, pose(0.));
    let (mut peak, mut rested) = (0f32, None);
    let frames = (until * hz).round() as usize;
    for frame in 1..=frames {
        let clock = frame as f32 / hz;
        let moving = popup.advance(clock, &pose);
        peak = peak.max(popup.peak());
        if !moving && rested.is_none() {
            rested = Some(clock);
        }
        if moving {
            rested = None;
        }
    }
    (popup, peak, rested)
}

#[test]
fn a_fade_leaves_the_liquid_still_and_asks_for_no_frame() {
    let fade = Motion {
        enter_scale: 1.,
        ..Motion::DEFAULT
    };
    let (popup, peak, rested) = run(
        PopupLiquid::preset(DockLiquid::Water, 1.),
        FLYOUT,
        fade,
        60.,
        0.5,
    );
    assert_eq!(peak, 0.);
    assert_eq!(rested, Some(1. / 60.));
    assert!(!popup.active());
}

/// A spring entrance rings the outline within its bound, then comes to rest: the time it takes is
/// stated in the report (water, amount 1), beside a Dock's after a landing.
#[test]
fn a_spring_entrance_rings_the_liquid_within_its_bound_then_rests() {
    for (name, kind) in [
        ("water", DockLiquid::Water),
        ("honey", DockLiquid::Honey),
        ("mercury", DockLiquid::Mercury),
    ] {
        let liquid = PopupLiquid::preset(kind, 1.);
        let (popup, peak, rested) = run(liquid, FLYOUT, spring(), 60., 4.);
        let rested = rested.expect("comes to rest within 4 s");
        eprintln!(
            "{name}: peak {peak:.2} px (bound {}), at rest after {rested:.2} s",
            popup.bound_px()
        );
        // Mercury is stiff: the same push swings it least.
        assert!(
            peak > 0.2 * popup.bound_px(),
            "{name}: the spring barely shows ({peak})"
        );
        assert!(peak <= popup.bound_px() + 1e-3, "{name}: {peak}");
        assert!(rested < 2.5, "{name}: {rested}");
    }
    // An amount of 4 swings further, and never past the bound.
    let (popup, peak, _) = run(
        PopupLiquid::preset(DockLiquid::Water, 4.),
        FLYOUT,
        spring(),
        60.,
        1.,
    );
    assert!(peak <= popup.bound_px() + 1e-3);
}

/// The Dock's settle time after a landing (water, amount 1), measured the same way, for the
/// report: the popup's must be of the same order.
#[test]
fn the_settle_times_are_the_docks() {
    use crate::dock_body::{DockBody, Item, Shape};
    let mut dock = DockBody::configured(DockLiquid::Water, 1., BodyParams::WATER);
    let shape = Shape {
        capsule: Capsule::new(600., 64., 18.),
        room: [16., 40., 16., 8.],
        row: 32.,
        size: 48.,
        stride: 56.,
    };
    let items: Vec<Item> = (0..10)
        .map(|at| Item {
            x: 28. + 56. * at as f32,
            half: 24.,
            top: -8.,
        })
        .collect();
    let centers: Vec<f32> = items.iter().map(|item| item.x).collect();
    let keys: Vec<String> = (0..10).map(|at| format!("app{at}")).collect();
    let start = std::time::Instant::now();
    let frame = |dock: &mut DockBody, at: usize| {
        dock.begin(start + std::time::Duration::from_secs_f32(at as f32 / 60.));
        dock.frame(
            crate::liquid::Frame {
                count: 10,
                key: |i| keys[i].as_str(),
                wave: |_| 1.,
                centers: &centers,
                length: 600.,
                stride: 56.,
                size: 48.,
                pointer: None,
                dragged: None,
            },
            shape,
            |_| 0.,
            &items,
        )
    };
    frame(&mut dock, 0);
    dock.land(300., 56.);
    let mut rested = None;
    for at in 1..=240 {
        if !frame(&mut dock, at) {
            rested = Some(at as f32 / 60.);
            break;
        }
    }
    let dock_rest = rested.expect("a Dock rests within 4 s");
    let (_, _, popup_rest) = run(
        PopupLiquid::preset(DockLiquid::Water, 1.),
        FLYOUT,
        spring(),
        60.,
        4.,
    );
    let popup_rest = popup_rest.expect("rests");
    eprintln!(
        "Dock after a landing: {dock_rest:.2} s; popup after a spring entrance: {popup_rest:.2} s"
    );
    assert!(
        popup_rest < 2. * dock_rest + 0.5,
        "{popup_rest} vs {dock_rest}"
    );
}

/// The same entrance at 60, 120 and 240 Hz leaves the liquid about where it was at the same time.
#[test]
fn the_liquid_does_not_depend_on_the_frame_rate() {
    let liquid = PopupLiquid::preset(DockLiquid::Water, 1.);
    let outline = |hz: f32| {
        let (popup, _, _) = run(liquid, FLYOUT, spring(), hz, 0.25);
        let mut ring = Vec::new();
        popup.body().outline_into(&mut ring);
        ring
    };
    let base = outline(60.);
    let swing = base.iter().fold(0f32, |m, d| m.max(d.abs()));
    assert!(swing > 0.5, "nothing moved: {swing}");
    for hz in [120., 240.] {
        let other = outline(hz);
        let most = base
            .iter()
            .zip(&other)
            .fold(0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(
            most < 0.15 * swing,
            "{hz} Hz: {most} px apart, swing {swing}"
        );
    }
}

/// A side with no room in the window never goes out of it; the others stay within the bound.
#[test]
fn a_side_with_no_room_is_pinned_and_the_outline_never_leaves_the_window() {
    let liquid = PopupLiquid::preset(DockLiquid::Water, 3.);
    let mut popup = PopupBody::new(&liquid, FLYOUT, [8.; 4], [0., 6., 6., 6.]).unwrap();
    let pose = entrance(spring(), (-32., 0.));
    popup.enter((-20., FLYOUT.1 / 2.), pose(0.));
    let mut points = Vec::new();
    for frame in 1..=90 {
        popup.advance(frame as f32 / 60., &pose);
        popup.body().points_into(&mut points);
        for (x, y) in &points {
            assert!(*x >= -1e-3, "left side out of the window at {x}");
            assert!(*x <= FLYOUT.0 + 5. && *y >= -5. && *y <= FLYOUT.1 + 5.);
        }
        assert!(popup.peak() <= popup.bound_px() + 1e-3);
    }
}

/// The exit goes on from the entrance: a zoom out sloshes the liquid until the popup is hidden.
#[test]
fn an_exit_that_zooms_sloshes_the_liquid() {
    let liquid = PopupLiquid::preset(DockLiquid::Water, 1.);
    let (mut popup, _, _) = run(liquid, FLYOUT, spring(), 60., 3.);
    assert!(!popup.active());
    let motion = Motion {
        exit: PopupMotion::Zoom,
        exit_ms: 160.,
        exit_scale: 0.9,
        ..Motion::DEFAULT
    };
    popup.leave((FLYOUT.0 / 2., FLYOUT.1 / 2.));
    let pose = |t: f32| {
        exit_pose(
            &motion,
            entry_progress(t * 1_000., motion.exit_ms),
            (0., 0.),
        )
    };
    let mut peak = 0f32;
    for frame in 1..=10 {
        popup.advance(frame as f32 / 60., pose);
        peak = peak.max(popup.peak());
    }
    // A zoom out from the middle only speeds up until the popup is hidden, 160 ms later: the
    // liquid has barely begun to move by then (a few hundredths of a pixel), which is right.
    eprintln!("exit: peak {peak:.3} px");
    assert!(peak > 0.01, "the exit left the liquid still ({peak})");
}

/// What a frame of the body costs, release (`cargo test --release -- --ignored`): a 360 x 480
/// flyout and a 1200 x 800 panel during a spring entrance, mean over the frames that step.
#[test]
#[ignore = "timing, run in release"]
fn cost_of_a_frame() {
    for (name, size) in [
        ("flyout 360x480", FLYOUT),
        ("panel 1200x800", PANEL),
        ("panel 1920x1080", (1920., 1080.)),
    ] {
        let liquid = PopupLiquid::preset(DockLiquid::Water, 1.);
        let margin = PopupBody::window_margin(&Tuning::DEFAULT, size, [12.; 4]);
        let mut popup = PopupBody::new(&liquid, size, [12.; 4], [margin; 4]).unwrap();
        let pose = entrance(spring(), (0., 32.));
        popup.enter((size.0 / 2., size.1 + 20.), pose(0.));
        let (cols, rows, _, cell) = popup.body().grid();
        let mut ring = Vec::new();
        let mut thickness = Vec::new();
        let mut points = Vec::new();
        let started = std::time::Instant::now();
        let frames = 60;
        let mut worst = 0f64;
        for frame in 1..=frames {
            let one = std::time::Instant::now();
            popup.advance(frame as f32 / 60., &pose);
            let body = popup.body_mut();
            body.points_into(&mut points);
            body.outline_into(&mut ring);
            body.thickness_into(&mut thickness);
            std::hint::black_box(popup.reach());
            worst = worst.max(one.elapsed().as_secs_f64());
        }
        let mean = started.elapsed().as_secs_f64() / frames as f64;
        eprintln!(
            "{name}: grid {cols}x{rows} of {cell:.1} px, {} nodes: mean {:.3} ms, worst {:.3} ms per frame",
            popup.body().nodes().len(),
            mean * 1e3,
            worst * 1e3
        );
    }
}

/// The pointer that moves over a liquid popup disturbs it where it goes, in the thickness
/// (what is seen through it ripples), and the liquid comes back to rest once it has gone.
#[test]
fn the_pointer_that_sweeps_a_popup_disturbs_its_liquid_then_it_rests() {
    let liquid = PopupLiquid::preset(DockLiquid::Water, 1.);
    let still = |_: f32| Pose::REST;
    // An Overlay: the screen holds its outline, there is no room around it.
    for room in [[8.; 4], [0.; 4]] {
        let mut body = PopupBody::new(&liquid, (360., 240.), [12.; 4], room).unwrap();
        assert!(!body.advance(1., still), "at rest before the pointer");
        let depths = |body: &PopupBody| -> Vec<f32> {
            (0..36)
                .flat_map(|col| (0..24).map(move |row| (col, row)))
                .map(|(col, row)| {
                    body.body()
                        .thickness(5. + 10. * col as f32, 5. + 10. * row as f32)
                })
                .collect()
        };
        let rest = depths(&body);
        let mut clock = 1.;
        for step in 0..20 {
            let x = 60. + 12. * step as f32;
            assert!(body.sweep((x, 120.), (x + 12., 124.)), "step {step}");
            clock += 1. / 120.;
            body.advance(clock, still);
        }
        assert!(body.active(), "the sweep moves the liquid");
        let deepest = depths(&body)
            .iter()
            .zip(&rest)
            .fold(0f32, |most, (now, rest)| most.max((now - rest).abs()));
        assert!(deepest > 0.05, "the thickness ripples: {deepest}");
        let mut frames = 0;
        while body.advance(clock, still) {
            clock += 1. / 120.;
            frames += 1;
            assert!(frames < 120 * 20, "the liquid never rests");
        }
        assert!(!body.active());
    }
}

/// Content that moves inside a liquid popup (a list that scrolls) drags its liquid along,
/// even with no wake of the pointer, and the liquid comes back to rest once it has stopped.
#[test]
fn content_that_scrolls_in_a_popup_stirs_its_liquid_then_it_rests() {
    let liquid = PopupLiquid {
        wake_strength: 0.,
        ..PopupLiquid::preset(DockLiquid::Water, 1.)
    };
    let still = |_: f32| Pose::REST;
    let mut body = PopupBody::new(&liquid, (360., 240.), [12.; 4], [8.; 4]).unwrap();
    assert!(
        !body.sweep((100., 100.), (110., 100.)),
        "no wake: the pointer does nothing"
    );
    let rest: Vec<f32> = (0..24)
        .map(|row| body.body().thickness(180., 5. + 10. * row as f32))
        .collect();
    let mut clock = 1.;
    // A wheel notch scrolls the list by a whole row, a long jump is held.
    for delta in [-48., -48., -300.] {
        assert!(body.stir((180., 120.), (0., delta), 320.));
        clock += 1. / 60.;
        body.advance(clock, still);
    }
    assert!(body.active());
    let deepest = (0..24)
        .map(|row| body.body().thickness(180., 5. + 10. * row as f32))
        .zip(&rest)
        .fold(0f32, |most, (now, rest)| most.max((now - rest).abs()));
    assert!(deepest > 0.05, "the thickness ripples: {deepest}");
    let mut frames = 0;
    while body.advance(clock, still) {
        clock += 1. / 120.;
        frames += 1;
        assert!(frames < 120 * 20, "the liquid never rests");
    }
    assert!(!body.stir((180., 120.), (0., 0.), 320.), "nothing moved");
    assert!(
        !body.stir((-5., 120.), (0., 40.), 320.),
        "outside the surface"
    );
    assert!(!body.stir((180., 120.), (0., f32::NAN), 320.));
}

/// A pointer that stands still, jumps, or is outside the surface is not a sweep.
#[test]
fn only_a_move_over_the_surface_is_a_sweep() {
    let liquid = PopupLiquid::preset(DockLiquid::Water, 1.);
    let mut body = PopupBody::new(&liquid, (360., 240.), [12.; 4], [8.; 4]).unwrap();
    assert!(!body.sweep((100., 100.), (100., 100.)));
    assert!(!body.sweep((10., 10.), (300., 200.)));
    assert!(!body.sweep((-20., 100.), (-10., 100.)));
    assert!(!body.sweep((100., 100.), (f32::NAN, 100.)));
    assert!(!body.active());
    let none = PopupLiquid::preset(DockLiquid::Water, 0.);
    assert!(PopupBody::new(&none, (360., 240.), [12.; 4], [8.; 4]).is_none());
}

/// The Wake strength scales how far the pointer pushes the liquid, 0 leaves no wake, and the
/// Wake width changes how it spreads.
#[test]
fn the_wake_settings_scale_the_sweep_of_a_popup() {
    let still = |_: f32| Pose::REST;
    let swept = |strength: f32, width: f32| -> (bool, f32) {
        let liquid = PopupLiquid {
            wake_strength: strength,
            wake_width: width,
            ..PopupLiquid::preset(DockLiquid::Water, 1.)
        };
        let mut body = PopupBody::new(&liquid, (360., 240.), [12.; 4], [8.; 4]).unwrap();
        let depths = |body: &PopupBody| -> Vec<f32> {
            (0..36)
                .flat_map(|col| (0..24).map(move |row| (col, row)))
                .map(|(col, row)| {
                    body.body()
                        .thickness(5. + 10. * col as f32, 5. + 10. * row as f32)
                })
                .collect()
        };
        let rest = depths(&body);
        let mut moved = false;
        let mut clock = 1.;
        for step in 0..10 {
            let x = 60. + 12. * step as f32;
            moved |= body.sweep((x, 120.), (x + 12., 124.));
            clock += 1. / 120.;
            body.advance(clock, still);
        }
        let deepest = depths(&body)
            .iter()
            .zip(&rest)
            .fold(0f32, |most, (now, rest)| most.max((now - rest).abs()));
        (moved, deepest)
    };
    let (_, base) = swept(1., 1.);
    let (_, strong) = swept(2., 1.);
    assert!(
        strong > base * 1.3,
        "a stronger wake pushes further: {base} then {strong}"
    );
    let (moved, none) = swept(0., 1.);
    assert!(!moved, "no wake, no sweep");
    assert_eq!(none, 0.);
    let (_, wide) = swept(1., 2.5);
    assert!(
        (wide - base).abs() > 1e-4,
        "the width changes the wake: {base} then {wide}"
    );
}

/// A notch of the wheel jumps a whole row: the liquid feels the move over
/// [`Tuning::stir_spread`], not as one jolt, so that a low popup does not rock in long crests.
#[test]
fn a_move_of_the_content_is_felt_over_its_spread() {
    let liquid = PopupLiquid {
        wake_strength: 0.,
        ..PopupLiquid::preset(DockLiquid::Water, 1.)
    };
    let still = |_: f32| Pose::REST;
    let mut body = PopupBody::new(&liquid, (560., 320.), [12.; 4], [8.; 4]).unwrap();
    let mut clock = 1.;
    body.advance(clock, still);
    assert!(body.stir((280., 160.), (0., -40.), 520.));
    clock += 1. / 60.;
    body.advance(clock, still);
    let left = body
        .stirs
        .iter()
        .map(|stir| stir.delta.1.abs())
        .sum::<f32>();
    assert!(
        left > 20.,
        "most of the move is still to come after one frame: {left}"
    );
    let spread = body.tuning.stir_spread;
    while clock < 1. + spread + 2. / 60. {
        clock += 1. / 60.;
        body.advance(clock, still);
    }
    assert!(
        body.stirs.is_empty(),
        "the move is all given within its spread"
    );
    assert!(body.active());
}

/// The Launcher opens on a row of tiles (181 px) and grows to six results (349 px): its liquid
/// covers the whole of it, and does what the liquid of a popup opened at that size does.
#[test]
fn a_popup_that_grows_takes_its_liquid_along() {
    let (small, large) = ((570., 181.), (570., 349.));
    let (radii, room) = ([12.; 4], [8.; 4]);
    let liquid = PopupLiquid::preset(DockLiquid::Water, 0.8);
    let mut grown = PopupBody::new(&liquid, small, radii, room).expect("it moves");
    grown.advance(0., |_| Pose::REST);
    assert!(
        !grown.stir((280., 260.), (0., -40.), 520.),
        "below the surface"
    );
    grown.fit(large, radii, room);
    let mut opened = PopupBody::new(&liquid, large, radii, room).expect("it moves");
    opened.advance(0., |_| Pose::REST);
    assert_eq!(grown.size(), opened.size());
    assert!(!grown.active(), "a still liquid stays still");
    for body in [&mut grown, &mut opened] {
        assert!(body.stir((280., 260.), (0., -40.), 520.));
    }
    for frame in 1..=60 {
        for body in [&mut grown, &mut opened] {
            body.advance(frame as f32 / 120., |_| Pose::REST);
        }
        for y in 1..34 {
            let y = y as f32 * 10.;
            let (a, b) = (
                grown.body().thickness(285., y),
                opened.body().thickness(285., y),
            );
            assert!((a - b).abs() < 0.2, "frame {frame}, y {y}: {a} and {b}");
        }
    }
}
