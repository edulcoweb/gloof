use super::*;
use crate::DockLiquid;
use std::time::Duration;

fn water() -> PopupLiquid {
    PopupLiquid::preset(DockLiquid::Water, 1.)
}

/// A floating capsule: 600 x 32 px, 8 px corners, 6 px of window all round.
fn capsule() -> BarBody {
    BarBody::new(&water(), (600., 32.), [8.; 4], [6.; 4]).expect("a body")
}

/// Runs `body` at 60 Hz for `seconds` from `start`, calling `each` after every frame.
fn run(
    body: &mut BarBody,
    start: Instant,
    seconds: f32,
    mut each: impl FnMut(&BarBody),
) -> Instant {
    let frames = (seconds * 60.) as u32;
    let mut now = start;
    for _ in 0..frames {
        now += Duration::from_micros(16_667);
        body.step(now);
        each(body);
    }
    now
}

#[test]
fn no_body_without_motion_or_room_to_move() {
    let still = PopupLiquid::preset(DockLiquid::Water, 0.);
    assert!(BarBody::new(&still, (600., 32.), [8.; 4], [6.; 4]).is_none());
    assert!(BarBody::new(&water(), (1., 32.), [8.; 4], [6.; 4]).is_none());
}

/// A Bar that nothing disturbs is not stepped: no frame, nothing drawn.
#[test]
fn a_calm_bar_steps_nothing() {
    let mut body = capsule();
    let start = Instant::now();
    assert!(!body.step(start));
    assert!(!body.step(start + Duration::from_millis(16)));
    assert!(!body.active());
    assert_eq!(body.peak(), 0.);
    assert_eq!(body.reach(), [0.; 4]);
}

/// A click splashes, stays within the bound of a thin Bar, and comes back to rest on its own.
#[test]
fn a_click_ripples_within_the_bound_then_settles() {
    let mut body = capsule();
    let cap = body.bound_px();
    // 0.5 of the 8 px radius, within 3.2 px (a tenth of the height).
    assert!((cap - 3.2).abs() < 1e-4, "{cap}");
    body.tap(300.);
    assert!(body.active());
    let mut most = 0f32;
    let mut deepest = 0f32;
    let start = Instant::now();
    body.step(start);
    let end = run(&mut body, start, 6., |body| {
        most = most.max(body.reach().into_iter().fold(0., f32::max));
        let mut thickness = Vec::new();
        let mut copy = body.body().clone();
        copy.thickness_into(&mut thickness);
        deepest = deepest.max(thickness.iter().fold(0f32, |m, h| m.max(h.abs())));
    });
    assert!(most > 0.2, "the outline moved {most} px");
    assert!(most <= cap + 1e-3, "beyond the bound: {most} > {cap}");
    assert!(deepest > 0.5, "the thickness moved {deepest} px");
    assert!(!body.active(), "still moving after 6 s");
    assert!(!body.step(end + Duration::from_millis(16)));
}

/// A band that fills its window has no room: its outline may only come in.
#[test]
fn a_side_without_room_only_comes_in() {
    let mut body = BarBody::new(&water(), (1280., 32.), [0.; 4], [0.; 4]).expect("a body");
    body.tap(640.);
    body.arrive(200.);
    let start = Instant::now();
    run(&mut body, start, 2., |body| {
        assert_eq!(body.reach(), [0.; 4], "out of its window");
    });
}

/// The pointer that sweeps pushes a wave; one that jumps (it came in from elsewhere) does not.
#[test]
fn a_sweep_pushes_and_a_jump_does_not() {
    let mut body = capsule();
    assert!(!body.sweep(100., 400.), "a jump of 300 px is no sweep");
    assert!(!body.active());
    assert!(body.sweep(100., 112.));
    assert!(body.active());
    let start = Instant::now();
    body.step(start);
    run(&mut body, start, 0.2, |_| {});
    assert!(body.peak() > 0., "the sweep moved nothing");
}

/// Every disturbance stays within the bound, at the strongest amount too.
#[test]
fn the_strongest_amount_stays_within_the_bound() {
    let loud = PopupLiquid::preset(DockLiquid::Water, crate::liquid::AMOUNT_MAX);
    let mut body = BarBody::new(&loud, (240., 28.), [14.; 4], [4.; 4]).expect("a body");
    let cap = body.bound_px();
    body.tap(20.);
    body.arrive(120.);
    body.splash(200.);
    body.hollow(60.);
    for step in 0..10 {
        body.sweep(10. + step as f32 * 8., 18. + step as f32 * 8.);
    }
    let start = Instant::now();
    run(&mut body, start, 3., |body| {
        let most = body.reach().into_iter().fold(0., f32::max);
        assert!(most <= cap + 1e-3, "{most} > {cap}");
        for i in 0..body.body().nodes().len() {
            let (lo, hi) = body.body().limits(i);
            assert!(lo >= -cap - 1e-3 && hi <= cap + 1e-3, "limits {lo} {hi}");
        }
    });
}

/// A capsule that grows (a Module opens in it) keeps its liquid and its bound follows.
#[test]
fn a_capsule_that_grows_keeps_its_motion() {
    let mut body = capsule();
    body.tap(300.);
    let start = Instant::now();
    body.step(start);
    let now = run(&mut body, start, 0.1, |_| {});
    body.fit((640., 32.), [8.; 4], [6.; 4]);
    assert_eq!(body.size(), (640., 32.));
    assert!(body.active());
    assert!(body.step(now + Duration::from_millis(16)));
}

/// The glass reads the lens, the bend and the glint of the Dock, the glint scaled by Highlights,
/// and shifts what it shows by the bound at most.
#[test]
fn the_optics_follow_the_highlights_and_the_bound() {
    let mut liquid = water();
    liquid.highlights = 0.5;
    let body = BarBody::new(&liquid, (600., 32.), [8.; 4], [6.; 4]).expect("a body");
    let [lens, swell, glint, most] = body.optics();
    assert_eq!((lens, swell), (40., 0.03));
    assert!((glint - 1.25).abs() < 1e-5, "{glint}");
    assert_eq!(most, body.bound_px());
}

/// The Wake strength scales how far the pointer pushes the liquid of a Bar, 0 leaves no
/// wake, and the Wake width changes how it spreads.
#[test]
fn the_wake_settings_scale_the_sweep_of_a_bar() {
    let swept = |strength: f32, width: f32| -> (bool, f32) {
        let liquid = PopupLiquid {
            wake_strength: strength,
            wake_width: width,
            ..water()
        };
        let mut body = BarBody::new(&liquid, (600., 32.), [8.; 4], [6.; 4]).expect("a body");
        let moved = body.sweep(100., 112.);
        let start = Instant::now();
        body.step(start);
        let mut peak = 0f32;
        run(&mut body, start, 0.2, |body| peak = peak.max(body.peak()));
        (moved, peak)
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
