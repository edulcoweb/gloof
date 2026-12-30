use loof_settings_model::drafts::{EffectsContent, EffectsDraft};
use loof_settings_model::effects::{Assignment, Catalog, EffectInfo};
use loof_style::popup_score::{Act, Origin, Span};

use super::page::{funnel_events, origin_label, pane_beside};
use super::presets::{PRESETS, apply, current};
use super::timeline::Event;
use super::*;

/// The manifest the core installs.
const EFFECT_TOML: &str =
    include_str!("../../../../loof-core/assets/effects/gloof-surface-motion/effect.toml");

/// The Effects draft of the demonstration (Popup motion on, nothing written) and the Effect.
fn demo_draft() -> (EffectsDraft, EffectInfo) {
    let snapshot = super::super::demo::snapshot();
    let draft = EffectsDraft::adopt(&snapshot);
    let catalog = Catalog::parse(&EffectsContent::from_value(&snapshot), None);
    let effect = catalog.effect(EFFECT).expect("Popup motion").clone();
    (draft, effect)
}

fn assignment(draft: &EffectsDraft) -> Assignment {
    draft.assignment(EFFECT).expect("an assignment")
}

/// A parameter of `effect.toml`: name, kind, default and bounds.
type Installed = (String, String, String, Option<(f64, f64, f64)>);

/// The parameters of `effect.toml`, by a reading of its lines.
fn installed() -> Vec<Installed> {
    let mut out: Vec<(String, String, String, [Option<f64>; 3])> = Vec::new();
    for line in EFFECT_TOML.lines().map(str::trim) {
        if let Some(name) = line
            .strip_prefix("[parameters.")
            .and_then(|rest| rest.strip_suffix(']'))
        {
            out.push((name.to_owned(), String::new(), String::new(), [None; 3]));
            continue;
        }
        let Some(last) = out.last_mut() else {
            continue;
        };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim().trim_matches('"').to_owned());
        match key {
            "kind" => last.1 = value,
            "default" => last.2 = value,
            "min" => last.3[0] = value.parse().ok(),
            "max" => last.3[1] = value.parse().ok(),
            "step" => last.3[2] = value.parse().ok(),
            _ => {}
        }
    }
    out.into_iter()
        .map(|(name, kind, default, bounds)| {
            let bounds = match bounds {
                [Some(min), Some(max), Some(step)] => Some((min, max, step)),
                _ => None,
            };
            (name, kind, default, bounds)
        })
        .collect()
}

#[test]
fn the_page_knows_every_parameter_of_the_installed_manifest() {
    let installed = installed();
    let ours = manifest();
    assert_eq!(installed.len(), ours.len(), "the same number of parameters");
    for ((name, kind, default, bounds), def) in installed.iter().zip(ours) {
        assert_eq!(name, &def.name, "the same order");
        let (our_kind, our_default) = match &def.kind {
            DefKind::Switch(on) => ("boolean", on.to_string()),
            DefKind::Number(value) => ("number", value.to_string()),
            DefKind::Length(value) => ("length", format!("{value}px")),
            DefKind::Choice(word) => ("choice", (*word).to_owned()),
        };
        assert_eq!(kind, our_kind, "{name}");
        let same_default = match (
            default.trim_end_matches("px").parse::<f64>(),
            our_default.trim_end_matches("px").parse::<f64>(),
        ) {
            (Ok(a), Ok(b)) => (a - b).abs() < 1e-9,
            _ => default == &our_default,
        };
        assert!(same_default, "{name}: {default} and {our_default}");
        assert_eq!(bounds, &def.bounds, "{name}");
    }
}

#[test]
fn nothing_written_is_a_zoom_and_a_fade_from_the_center_mirrored() {
    let (draft, effect) = demo_draft();
    let score = score_of(&effect, &assignment(&draft), None);
    assert_eq!(score.origin, Origin::CENTER);
    assert_eq!((score.enter_ms, score.exit_ms), (180., 140.));
    assert!(score.exit.is_none(), "the exit mirrors the entrance");
    let on: Vec<Component> = Component::ALL
        .into_iter()
        .filter(|component| component.span(&score.enter).on)
        .collect();
    assert_eq!(on, [Component::Zoom, Component::Fade]);
    assert_eq!(score.enter.zoom_from, 0.92);
    assert_eq!(score.enter.zoom.curve, [0.2, 0.8, 0.2, 1.]);
    assert_eq!(score.enter.bounce.start, 0.6);
    assert_eq!(score.enter.bounce.curve, Span::LINEAR);
    // A length reads as its number, a percentage of the funnel as a share.
    assert_eq!(score.enter.slide_distance, 32.);
    assert!((score.enter.deform.neck - 0.08).abs() < 1e-6);
    assert_eq!(score.enter.deform.perspective, 800.);
}

/// The names of the parameters written for the Effect in `draft`.
fn written(draft: &EffectsDraft) -> Vec<String> {
    assignment(draft).parameters.keys().cloned().collect()
}

fn preset(id: &str) -> &'static presets::Preset {
    PRESETS.iter().find(|preset| preset.id == id).unwrap()
}

#[test]
fn every_preset_writes_what_selects_it_again_on_its_tab() {
    for phase in [Phase::Entrance, Phase::Exit] {
        for preset in PRESETS {
            let (mut draft, effect) = demo_draft();
            apply(&mut draft, &effect, None, &preset, phase);
            let assignment = assignment(&draft);
            let values = Values::new(&effect, &assignment, None);
            assert_eq!(
                current(&values, phase).map(|found| found.id),
                Some(preset.id),
                "{phase:?} {}",
                preset.id
            );
        }
    }
}

#[test]
fn a_preset_of_the_entrance_writes_the_entrance_alone() {
    for preset in PRESETS {
        let (mut draft, effect) = demo_draft();
        apply(&mut draft, &effect, None, &preset, Phase::Entrance);
        for name in written(&draft) {
            assert!(!name.starts_with("exit-"), "{}: {name}", preset.id);
        }
        // Over an exit set apart, the exit stays as it was, apart.
        let (mut draft, effect) = demo_draft();
        put(
            &mut draft,
            &effect,
            None,
            "exit-mirror",
            serde_json::Value::Bool(false),
        );
        put_number(&mut draft, &effect, None, "exit-zoom-from", 0.5);
        apply(&mut draft, &effect, None, &preset, Phase::Entrance);
        let assignment = assignment(&draft);
        let values = Values::new(&effect, &assignment, None);
        assert!(!values.mirrored(), "{}", preset.id);
        assert_eq!(values.number("exit-zoom-from"), 0.5, "{}", preset.id);
    }
}

#[test]
fn a_preset_of_the_exit_writes_the_exit_alone_as_its_entrance_backwards() {
    let spiral = preset("spiral");
    let (mut draft, effect) = demo_draft();
    put_number(&mut draft, &effect, None, "zoom-from", 0.5);
    apply(&mut draft, &effect, None, spiral, Phase::Exit);
    for name in written(&draft) {
        assert!(
            name.starts_with("exit-") || name == "zoom-from",
            "the entrance is not touched: {name}"
        );
    }
    let assignment_now = assignment(&draft);
    let values = Values::new(&effect, &assignment_now, None);
    assert!(!values.mirrored(), "the exit is set apart");
    assert_eq!(values.number("zoom-from"), 0.5);
    assert_eq!(
        values.origin(),
        Origin::CENTER,
        "the origin is the entrance's"
    );
    // What it plays is the preset's entrance backwards.
    let (mut alone, _) = demo_draft();
    apply(&mut alone, &effect, None, spiral, Phase::Entrance);
    let entrance = score_of(&effect, &assignment(&alone), None)
        .enter
        .mirrored();
    let exit = values.score().exit.expect("an exit of its own");
    for component in Component::ALL {
        let (a, b) = (component.span(&entrance), component.span(&exit));
        assert_eq!(a.on, b.on, "{component:?}");
        if a.on {
            assert!((a.start - b.start).abs() < 1e-3, "{component:?}");
            assert!((a.end - b.end).abs() < 1e-3, "{component:?}");
            for (x, y) in a.curve.iter().zip(b.curve) {
                assert!((x - y).abs() < 1e-3, "{component:?}");
            }
        }
    }
    assert_eq!(exit.zoom_from, 0.);
    assert_eq!(exit.deform.turns, 2.);
    assert_eq!(values.score().exit_ms, 400.);
    // No preset is shown on the exit while it mirrors.
    put(
        &mut draft,
        &effect,
        None,
        "exit-mirror",
        serde_json::Value::Bool(true),
    );
    let assignment_now = assignment(&draft);
    let values = Values::new(&effect, &assignment_now, None);
    assert!(current(&values, Phase::Exit).is_none());
}

#[test]
fn a_preset_switches_on_its_components_alone_and_keeps_the_values_of_the_others() {
    let (mut draft, effect) = demo_draft();
    put_number(&mut draft, &effect, None, "rotation-angle", 45.);
    apply(
        &mut draft,
        &effect,
        None,
        preset("magic-lamp"),
        Phase::Entrance,
    );
    let score = score_of(&effect, &assignment(&draft), None);
    let on: Vec<Component> = Component::ALL
        .into_iter()
        .filter(|component| component.span(&score.enter).on)
        .collect();
    assert_eq!(on, [Component::Funnel]);
    assert_eq!(score.origin, Origin::Trigger);
    assert_eq!(score.enter.deform.curve, [0.55, 0.06, 0.68, 0.19]);
    assert_eq!(score.enter.deform.bend_end, 0.25);
    assert_eq!(score.enter_ms, 300.);
    // The rotation is off, its angle kept.
    assert_eq!(score.enter.deform.rotation, 45.);
}

#[test]
fn the_default_of_the_effect_is_removed_rather_than_written() {
    let (mut draft, effect) = demo_draft();
    put_number(&mut draft, &effect, None, "zoom-from", 0.5);
    assert!(assignment(&draft).has_value(None, "zoom-from"));
    put_number(&mut draft, &effect, None, "zoom-from", 0.92);
    assert!(!assignment(&draft).has_value(None, "zoom-from"));
}

/// `Mirror the entrance` switched to `on` in `draft`, as the page does.
fn switch_mirror(draft: &mut EffectsDraft, effect: &EffectInfo, on: bool) {
    let assignment_now = assignment(draft);
    let values = Values::new(effect, &assignment_now, None);
    set_mirror(draft, effect, None, &values, on);
}

#[test]
fn turning_the_mirror_off_the_first_time_keeps_what_the_exit_plays() {
    let (mut draft, effect) = demo_draft();
    apply(&mut draft, &effect, None, preset("spiral"), Phase::Entrance);
    let before = score_of(&effect, &assignment(&draft), None);
    assert!(!exit_has_own(&assignment(&draft), None));
    switch_mirror(&mut draft, &effect, false);
    let after = score_of(&effect, &assignment(&draft), None);
    assert!(after.exit.is_some(), "the exit has its own components");
    assert!(exit_has_own(&assignment(&draft), None), "they are written");
    let (a, b): (Act, Act) = (before.exit_act(), after.exit_act());
    for component in Component::ALL {
        let (a, b) = (component.span(&a), component.span(&b));
        assert_eq!(a.on, b.on, "{component:?}");
        if a.on {
            assert!((a.start - b.start).abs() < 0.011, "{component:?}");
            assert!((a.end - b.end).abs() < 0.011, "{component:?}");
            for (x, y) in a.curve.iter().zip(b.curve) {
                assert!((x - y).abs() < 0.011, "{component:?}");
            }
        }
    }
    assert_eq!(a.zoom_from, b.zoom_from);
    assert_eq!(a.deform.turns, b.deform.turns);
}

#[test]
fn the_mirror_is_a_switch_that_never_takes_the_exit_values_away() {
    let (mut draft, effect) = demo_draft();
    // An exit of its own: the Folds, from a preset of the exit, then one value changed.
    apply(&mut draft, &effect, None, preset("folds"), Phase::Exit);
    put_number(&mut draft, &effect, None, "exit-folds-count", 7.);
    let own = score_of(&effect, &assignment(&draft), None)
        .exit
        .expect("an exit of its own");
    let written_before = assignment(&draft).parameters.clone();
    // On: the exit mirrors, its values are all kept.
    switch_mirror(&mut draft, &effect, true);
    let mirrored = assignment(&draft);
    assert!(score_of(&effect, &mirrored, None).exit.is_none());
    for (name, value) in &written_before {
        if name != "exit-mirror" {
            assert_eq!(mirrored.parameters.get(name), Some(value), "{name}");
        }
    }
    // The entrance changes meanwhile: off again, the exit plays its own values, not the entrance's.
    apply(&mut draft, &effect, None, preset("spiral"), Phase::Entrance);
    switch_mirror(&mut draft, &effect, false);
    let again = score_of(&effect, &assignment(&draft), None)
        .exit
        .expect("its own exit again");
    assert_eq!(again, own);
    assert_eq!(again.deform.fold_count, 7.);
}

#[test]
fn an_exit_without_values_of_its_own_is_seeded_from_the_entrance() {
    let (mut draft, effect) = demo_draft();
    // Only the duration and the switch: not values of the exit's components.
    put_number(&mut draft, &effect, None, "exit-duration", 300.);
    assert!(!exit_has_own(&assignment(&draft), None));
    apply(&mut draft, &effect, None, preset("spiral"), Phase::Entrance);
    switch_mirror(&mut draft, &effect, false);
    let exit = score_of(&effect, &assignment(&draft), None)
        .exit
        .expect("seeded");
    assert!(exit.rotation.on && exit.zoom.on && !exit.fade.on);
    assert_eq!(exit.deform.turns, 2.);
}

#[test]
fn the_events_of_the_funnel_stand_on_its_bar() {
    let span = Span {
        on: true,
        start: 0.2,
        end: 0.6,
        curve: Span::LINEAR,
    };
    let exit = funnel_events(Phase::Exit, &span, 0.5, 0.25);
    assert_eq!(exit[0].0, Event::SidesBent);
    assert!((exit[0].1 - 0.4).abs() < 1e-6);
    assert!((exit[1].1 - 0.3).abs() < 1e-6);
    // The entrance plays the exit backwards.
    let entrance = funnel_events(Phase::Entrance, &span, 0.5, 0.25);
    assert!((entrance[0].1 - 0.4).abs() < 1e-6);
    assert!((entrance[1].1 - 0.5).abs() < 1e-6);
}

#[test]
fn every_origin_has_a_name_and_a_word() {
    let names: std::collections::HashSet<&str> = (0..9u8)
        .map(Origin::Point)
        .chain([Origin::Trigger, Origin::Cursor])
        .map(origin_label)
        .collect();
    assert_eq!(names.len(), 11);
    for word in ORIGINS {
        assert!(Origin::from_word(word).is_some(), "{word}");
    }
}

#[test]
fn the_pane_stands_beside_the_list_only_with_its_least_width() {
    // 216 + 208 + 2 × 16 + 282 = 738.
    assert_eq!(pane_beside(738., 16.), Some(282.));
    assert_eq!(pane_beside(810., 16.), Some(354.));
    assert_eq!(pane_beside(737., 16.), None);
    assert_eq!(pane_beside(520., 16.), None);
}
