//! The hill of the outline as the Effect Dock organic motion sets it: there while the
//! background follows the icons, as high above them as the margin says, as round as the smoothness
//! says, and changed live by a change of the Effect, with nothing of it without.

use super::sequences::{Replay, Setup, window};
use super::*;

const NONE: Setup = Setup {
    response: false,
    unpin: false,
};

/// The style the Effect writes for `pairs` (`dock.motion.wave.*` without its prefix, or a whole id),
/// over the registry defaults.
fn styled(pairs: &[(&str, &str)]) -> loof_style::Style {
    let registry = loof_registry::Registry;
    let tokens = loof_style::dock::tokens();
    let layer = loof_style::Layer {
        origin: loof_style::Origin::Effect,
        declarations: pairs
            .iter()
            .map(|(name, raw)| {
                let id = if name.contains('.') {
                    (*name).to_owned()
                } else {
                    format!("dock.motion.wave.{name}")
                };
                let param = registry.param(&id).expect("registry id");
                loof_style::Declaration {
                    name: param
                        .aliases
                        .first()
                        .map_or(id, |alias| (*alias).to_owned()),
                    raw: (*raw).to_owned(),
                }
            })
            .collect(),
    };
    let style = loof_style::resolve(tokens, &[loof_style::derive::registry_layer(tokens), layer]);
    assert!(style.issues.is_empty(), "{:#?}", style.issues);
    style
}

/// A settled Dock of four pinned applications, its capsule 120 px under the top of its window (the
/// hill needs the room above, and a limit to reach), the pointer over the second one, the magnification as `pairs` say.
fn hovered(pairs: &[(&str, &str)]) -> Replay {
    let mut replay = Replay::new(
        NONE,
        &["a", "b", "c", "d"],
        vec![window(1, "a"), window(2, "b")],
    );
    *replay.dock.capsule.borrow_mut() = Some(gpui::Bounds::new(
        gpui::point(gpui::px(0.), gpui::px(120.)),
        gpui::size(gpui::px(800.), gpui::px(60.)),
    ));
    replay.run(2_000);
    let now = replay.at(2_000);
    replay.dock.restyle(&styled(pairs), true, now);
    hover(&mut replay.dock, 1);
    replay
}

/// The pointer on the item `at`, every wave at the scale it aims at.
fn hover(dock: &mut Dock, at: usize) {
    dock.pointer = Some(dock.content_left() + dock.centers()[at]);
    dock.over_capsule = true;
    let targets: Vec<f32> = (0..dock.apps.len())
        .map(|index| dock.wave_target(index))
        .collect();
    for (app, target) in dock.apps.iter_mut().zip(targets) {
        app.wave = Transition::at_rest(target);
    }
}

/// The samples of the hill this frame, none while no hill is laid.
fn samples(replay: &mut Replay) -> Vec<f32> {
    let now = replay.at(2_000);
    replay.dock.update_hill(now);
    replay
        .dock
        .hill
        .as_ref()
        .filter(|state| state.raised)
        .map(|state| state.profile.heights().to_vec())
        .unwrap_or_default()
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().copied().fold(0., f32::max)
}

/// How many samples stand above half the peak: how wide the hill is.
fn width(samples: &[f32]) -> usize {
    let half = peak(samples) / 2.;
    samples.iter().filter(|height| **height > half).count()
}

/// The capsule has no material of its own: the one that follows the hill wherever it is run.
const PLAIN: (&str, &str) = ("dock.background.material", "off");

const ON: &[(&str, &str)] = &[PLAIN, ("scale", "2"), ("follow", "1")];

fn with<'a>(extra: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    ON.iter().chain(extra).copied().collect()
}

#[test]
fn without_the_effect_the_background_does_not_follow() {
    // The registry's defaults, a magnification on: the Effect is what turns the hill on.
    let mut replay = hovered(&[PLAIN, ("scale", "2")]);
    assert!(replay.dock.hill.is_none());
    assert!(samples(&mut replay).is_empty());
    assert!(replay.dock.hill_paint().is_none());
}

#[test]
fn the_background_follows_the_magnified_icons_when_the_effect_says_so() {
    let mut replay = hovered(ON);
    assert!(replay.dock.hill.is_some());
    let hill = samples(&mut replay);
    assert!(
        peak(&hill) > 4.,
        "the outline rose over the icons ({})",
        peak(&hill)
    );
    // At rest nothing stands out: no hill is laid.
    let now = replay.at(2_000);
    replay.dock.pointer = None;
    replay.dock.over_capsule = false;
    for app in &mut replay.dock.apps {
        app.wave = Transition::at_rest(1.);
    }
    replay.dock.update_hill(now);
    assert!(!replay.dock.hill.as_ref().unwrap().raised);
}

#[test]
fn the_margin_sets_how_far_the_outline_stands_above_the_icons() {
    let high = peak(&samples(&mut hovered(&with(&[("margin", "20px")]))));
    let default = peak(&samples(&mut hovered(ON)));
    let none = peak(&samples(&mut hovered(&with(&[("margin", "0px")]))));
    assert!(
        high > default && default > none,
        "{none} < {default} < {high}"
    );
    eprintln!("margin 0: {none}, 8: {default}, 20: {high}");
    // The outline stands over the icons by the margin, and a little more where the blur of the hill
    // takes some of it off the icons that stand lower than their neighbours.
    assert!((default - none - 8.).abs() < 0.5, "{default} - {none}");
    // A bump that has only just come out of the capsule is cleared by less than the margin (the
    // margin comes in with it), so a very large one does not quite add up.
    assert!(
        (high - none) > 10. && (high - none) < 20.5,
        "{high} - {none}"
    );
}

#[test]
fn the_smoothness_sets_how_round_the_outline_is() {
    let tight = width(&samples(&mut hovered(&with(&[("smoothness", "0.3")]))));
    let default = width(&samples(&mut hovered(ON)));
    let wide = width(&samples(&mut hovered(&with(&[("smoothness", "2")]))));
    assert!(
        tight < default && default < wide,
        "{tight} < {default} < {wide}"
    );
}

#[test]
fn the_effect_changes_the_hill_of_a_running_dock() {
    let mut replay = hovered(ON);
    let before = peak(&samples(&mut replay));
    // A bigger margin, applied by a restyle: the same hill state, laid again higher.
    let now = replay.at(2_000);
    replay
        .dock
        .restyle(&styled(&with(&[("margin", "20px")])), true, now);
    hover(&mut replay.dock, 1);
    let after = peak(&samples(&mut replay));
    assert!(after > before + 2., "{before} -> {after}");
    // The background stops following: the capsule is its rounded rectangle again.
    replay
        .dock
        .restyle(&styled(&[PLAIN, ("scale", "2")]), true, now);
    hover(&mut replay.dock, 1);
    assert!(replay.dock.hill.is_none());
    assert!(samples(&mut replay).is_empty());
    // And follows again.
    replay.dock.restyle(&styled(ON), true, now);
    hover(&mut replay.dock, 1);
    assert!(peak(&samples(&mut replay)) > 4.);
}

#[test]
fn what_the_dock_reads_is_held_within_the_bounds_of_the_registry() {
    let read = |pairs: &[(&str, &str)]| dock_theme::magnification(&styled(pairs));
    let wild = read(&[("margin", "99px"), ("smoothness", "9")]);
    assert_eq!((wild.margin, wild.smoothness), (24., 2.));
    let tiny = read(&[("margin", "0px"), ("smoothness", "0")]);
    assert_eq!((tiny.margin, tiny.smoothness), (0., 0.3));
    let registry = loof_registry::Registry;
    for (id, low, high) in [
        ("dock.motion.wave.margin", 0., 24.),
        ("dock.motion.wave.smoothness", 0.3, 2.),
        ("effects.dock-organic-motion.edge-margin", 0., 24.),
        ("effects.dock-organic-motion.edge-smoothness", 0.3, 2.),
    ] {
        let param = registry.param(id).expect(id);
        assert_eq!((param.min, param.max), (Some(low), Some(high)), "{id}");
    }
    // Off by default at the Theme, on by default in the Effect.
    assert!(!read(&[]).follow);
    assert!(read(&[("follow", "1")]).follow);
    assert_eq!(
        registry
            .param("effects.dock-organic-motion.edge-follow")
            .unwrap()
            .default,
        "1"
    );
    assert_eq!(
        registry
            .param("effects.dock-organic-motion.edge-margin")
            .unwrap()
            .default,
        "8px"
    );
}

/// A Module of the capsule that the wave enlarges raises the outline as long as the wave
/// draws it. A clock, wider than an icon, raises a wider hill than an icon at the same scale.
#[test]
fn the_background_follows_a_magnified_module_as_long_as_it_is_drawn() {
    let mut replay = hovered(ON);
    let config = serde_json::json!({
        "center": [
            { "type": "applications", "options": {} },
            { "type": "datetime", "options": {} },
        ],
    });
    replay.dock.configure(&config, true);
    replay.run(2_000);
    let now = replay.at(2_000);
    replay.dock.restyle(&styled(ON), true, now);
    let clock = replay.dock.apps.len();
    let wide = replay
        .dock
        .wave_span(&replay.dock.modules.1[0])
        .expect("a clock rides the wave");
    let icon_size = replay.dock.theme.size();
    assert!(
        wide > icon_size * 1.2,
        "the clock is wider than an icon: {wide} > {icon_size}"
    );
    let at_rest = |dock: &mut Dock| {
        for app in &mut dock.apps {
            app.wave = Transition::at_rest(1.);
        }
        for wave in &mut dock.module_waves {
            *wave = Transition::at_rest(1.);
        }
    };

    // An icon at the scale of 2.
    at_rest(&mut replay.dock);
    replay.dock.apps[1].wave = Transition::at_rest(2.);
    let icon = samples(&mut replay);
    // The clock at the same scale.
    at_rest(&mut replay.dock);
    let slot = replay.dock.modules.0.len();
    assert!(
        replay.dock.module_centers()[slot].is_some(),
        "{clock} apps, then the clock"
    );
    replay.dock.module_waves[slot] = Transition::at_rest(2.);
    let module = samples(&mut replay);
    assert!(
        peak(&module) > 4.,
        "the outline rose over the clock ({})",
        peak(&module)
    );
    assert!(
        width(&module) > width(&icon),
        "as long as the clock is drawn: {} > {}",
        width(&module),
        width(&icon)
    );
}
