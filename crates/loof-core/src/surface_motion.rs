//! The 40 Theme parameters that moved to the Effect `gloof-surface-motion`.
//!
//! Until Theme format 14 a Theme set how Flyout, Panel and Overlay enter and leave, in
//! `surfaces.{common,flyout,panel,overlay}.animation.{enter,exit}.*`. The Theme no longer holds any
//! motion: its migration drops those keys ([`retired_keys`]), and what a Theme had customised in
//! `common` is carried over to the Effect's assignment ([`carry_over`]), so that the popups keep
//! moving as the user set them.

use std::collections::{BTreeMap, BTreeSet};

use loof_style::PopupEasing;
use loof_style::easing::CubicBezier;
use loof_style::popup_motion::{PresentationKind, bezier};

use crate::effects::{EffectRuntime, ParameterValue};

/// The parts of a surface the Theme animated.
const OBJECTS: [&str; 4] = ["common", "flyout", "overlay", "panel"];
/// `(phase, id segment, CSS segment)` of each of the ten parameters of an object.
const FIELDS: [(&str, &str, &str); 10] = [
    ("enter", "preset", "animation"),
    ("enter", "duration", "duration"),
    ("enter", "easing", "easing"),
    ("enter", "scale", "scale"),
    ("enter", "origin", "origin"),
    ("enter", "distance", "distance"),
    ("exit", "preset", "animation"),
    ("exit", "duration", "duration"),
    ("exit", "easing", "easing"),
    ("exit", "scale", "scale"),
];

fn id_of(object: &str, phase: &str, field: &str) -> String {
    format!("surfaces.{object}.animation.{phase}.{field}")
}

fn css_of(object: &str, phase: &str, field: &str) -> String {
    let prefix = if object == "common" {
        "popup-surface"
    } else {
        object
    };
    format!("--{prefix}-{phase}-{field}")
}

/// Every key the retired parameters went by: their canonical id, then the CSS custom property name
/// an old document (format 3 and older) spelt them with. 40 of each.
pub(crate) fn retired_keys() -> Vec<(String, String)> {
    OBJECTS
        .iter()
        .flat_map(|object| {
            FIELDS.iter().map(move |(phase, field, css)| {
                (id_of(object, phase, field), css_of(object, phase, css))
            })
        })
        .collect()
}

/// Removes the retired keys from `values`, by id and by CSS name, and returns what they held keyed
/// by id (a value under both spellings keeps the id's).
pub(crate) fn take_retired(values: &mut BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut removed = BTreeMap::new();
    for (id, css) in retired_keys() {
        let by_css = values.remove(&css);
        if let Some(raw) = values.remove(&id).or(by_css) {
            removed.insert(id, raw);
        }
    }
    removed
}

/// What the Effect's assignment takes from a Theme: the values that differ from the Effect's
/// defaults, the Presentations still animated, and what could not be carried (one line each, for the
/// log).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Carry {
    pub parameters: BTreeMap<String, ParameterValue>,
    pub kinds: BTreeSet<PresentationKind>,
    pub dropped: Vec<String>,
}

impl Carry {
    /// Does it change nothing about the assignment a new profile gets?
    pub(crate) fn is_default(&self) -> bool {
        self.parameters.is_empty() && self.kinds.len() == PresentationKind::ALL.len()
    }
}

/// The Effect's default for each parameter, as a canonical value.
fn default_of(phase: &str, field: &str) -> ParameterValue {
    match (phase, field) {
        ("enter", "preset") => text("zoom"),
        ("exit", "preset") => text("fade"),
        ("enter", "duration") => ParameterValue::Number(180.),
        ("exit", "duration") => ParameterValue::Number(140.),
        ("enter", "easing") => text("emphasized"),
        ("exit", "easing") => text("accelerate"),
        ("enter", "scale") => ParameterValue::Number(0.92),
        ("exit", "scale") => ParameterValue::Number(0.96),
        ("enter", "origin") => text("auto"),
        _ => text("32px"),
    }
}

fn text(value: &str) -> ParameterValue {
    ParameterValue::Text(value.to_owned())
}

/// The name of the Effect's parameter that a Theme `phase` and `field` became.
fn parameter_name(phase: &str, field: &str) -> String {
    match (phase, field) {
        (phase, "preset") => phase.to_owned(),
        // The origin and the travel only belong to the entrance, and the Effect names them alone.
        (_, "origin" | "distance") => field.to_owned(),
        (phase, field) => format!("{phase}-{field}"),
    }
}

/// Reads `removed` (what a Theme held, by id) as the Effect's settings.
pub(crate) fn carry_over(removed: &BTreeMap<String, String>) -> Carry {
    let mut parameters = BTreeMap::new();
    let mut dropped = Vec::new();
    let mut kinds = BTreeSet::new();
    // A value is a reference to the common one (`{surfaces.common...}`, `var(...)`) or a literal.
    let literal = |object: &str, phase: &str, field: &str| -> Option<String> {
        let raw = removed.get(&id_of(object, phase, field))?.trim();
        (!raw.is_empty() && !raw.starts_with('{') && !raw.starts_with("var("))
            .then(|| raw.to_owned())
    };
    // The value a Presentation had: its own literal, else the common one, else the default.
    let canonical = |object: &str, phase: &str, field: &str| -> Option<ParameterValue> {
        let raw = literal(object, phase, field).or_else(|| literal("common", phase, field));
        match raw {
            Some(raw) => parse(phase, field, &raw),
            None => Some(default_of(phase, field)),
        }
    };
    for (phase, field, _) in FIELDS {
        match literal("common", phase, field) {
            None => {}
            Some(raw) => match parse(phase, field, &raw) {
                Some(value) if value != default_of(phase, field) => {
                    parameters.insert(parameter_name(phase, field), value);
                }
                Some(_) => {}
                None => dropped.push(format!(
                    "`{}` = `{raw}` is not a value Popup motion has",
                    id_of("common", phase, field)
                )),
            },
        }
    }
    let common = |phase: &str, field: &str| canonical("common", phase, field);
    for (kind, object) in [
        (PresentationKind::Flyout, "flyout"),
        (PresentationKind::Panel, "panel"),
        (PresentationKind::Overlay, "overlay"),
    ] {
        let none = text("none");
        let silent = canonical(object, "enter", "preset") == Some(none.clone())
            && canonical(object, "exit", "preset") == Some(none);
        if !silent {
            kinds.insert(kind);
        }
        for (phase, field, _) in FIELDS {
            // A Presentation that stays still keeps nothing else of its own.
            if silent && field == "preset" {
                continue;
            }
            let Some(own) = literal(object, phase, field) else {
                continue;
            };
            if canonical(object, phase, field) != common(phase, field) {
                dropped.push(format!(
                    "`{}` = `{own}` applied to the {object} alone, which Popup motion no longer \
                     tells apart",
                    id_of(object, phase, field)
                ));
            }
        }
    }
    // What the Theme set is an entrance of version 1 (`enter`, a preset): the Effect's version 2 has
    // its components, and version 3 plays them as a score. A Theme that customised nothing
    // leaves the Effect at its defaults.
    crate::effects::upgrade_surface_motion_parameters(&mut parameters);
    if !parameters.is_empty() {
        crate::effects::upgrade_surface_motion_v2_parameters(&mut parameters);
    }
    Carry {
        parameters,
        kinds,
        dropped,
    }
}

/// Hands the motion a Theme had, as it migrated, over to the Effects: `removed` is what the active
/// Theme held of the 40 parameters, by id. Logged, never fatal: a Theme that cannot hand it over
/// only leaves the popups with the Effect's defaults.
pub(crate) fn hand_over(effects: Option<&EffectRuntime>, removed: &BTreeMap<String, String>) {
    let carry = carry_over(removed);
    for line in &carry.dropped {
        eprintln!("[loof-core] Theme popup motion not carried over to Popup motion: {line}");
    }
    let Some(effects) = effects else {
        eprintln!(
            "[loof-core] Theme popup motion not carried over to Popup motion: no Effect library"
        );
        return;
    };
    match effects.adopt_surface_motion(&carry) {
        Ok(true) => eprintln!(
            "[loof-core] Theme popup motion carried over to Popup motion ({} setting(s), {}              Presentation(s) animated)",
            carry.parameters.len(),
            carry.kinds.len()
        ),
        Ok(false) => {}
        Err(error) => {
            eprintln!("[loof-core] Theme popup motion not carried over to Popup motion: {error}");
        }
    }
}

/// `value` as the Effect's setting `phase` `field`, or `None` when it is not one the Effect has.
fn parse(phase: &str, field: &str, raw: &str) -> Option<ParameterValue> {
    let raw = raw.trim().trim_matches(['"', '\'']).trim();
    match field {
        "preset" => preset(phase, raw).map(text),
        "duration" => {
            let ms = if let Some(ms) = raw.strip_suffix("ms") {
                ms.trim().parse::<f64>().ok()?
            } else if let Some(seconds) = raw.strip_suffix('s') {
                seconds.trim().parse::<f64>().ok()? * 1_000.
            } else {
                raw.parse::<f64>().ok()?
            };
            Some(ParameterValue::Number(snap(ms, 0., 1_000., 10., 0.)))
        }
        "scale" => {
            let scale = raw.parse::<f64>().ok()?;
            Some(ParameterValue::Number(snap(scale, 0.5, 1., 0.01, 0.5)))
        }
        "origin" => ["auto", "trigger", "center", "nearest-edge", "cursor"]
            .contains(&raw)
            .then(|| text(raw)),
        "distance" => {
            let pixels = raw
                .strip_suffix("px")
                .unwrap_or(raw)
                .trim()
                .parse::<f64>()
                .ok()?;
            let pixels = snap(pixels, 0., 240., 2., 0.);
            Some(text(&format!("{pixels}px")))
        }
        "easing" => easing(phase, raw).map(text),
        _ => None,
    }
}

/// The Effect's keyword for a Theme preset; the retired presets played as a fade.
fn preset(phase: &str, raw: &str) -> Option<&'static str> {
    let name = raw
        .strip_prefix("popup-enter-")
        .or_else(|| raw.strip_prefix("popup-exit-"))
        .unwrap_or(raw);
    let entrance = match name {
        "none" => "none",
        "fade" | "radial-reveal" | "envelope" | "genie" => "fade",
        "zoom-center" | "zoom" => "zoom",
        "grow-trigger" | "grow" => "grow",
        "spring" => "spring",
        "slide-trigger" | "slide" => "slide",
        _ => return None,
    };
    if phase == "enter" {
        return Some(entrance);
    }
    // The exit has three: the zoom of a grow or a spring played as the zoom, a slide as a fade.
    Some(match entrance {
        "zoom" | "grow" | "spring" => "zoom",
        "none" => "none",
        _ => "fade",
    })
}

/// The nearest of the curves the Effect offers to a Theme's `raw` curve: itself when it is one of
/// them (`cubic-bezier(.2, .8, .2, 1)` is `emphasized` on the way in, `cubic-bezier(.4, 0, 1, 1)`
/// is `accelerate` on the way out).
fn easing(phase: &str, raw: &str) -> Option<&'static str> {
    let wanted = curve_of(raw)?;
    let offered: [(&str, PopupEasing); 4] = if phase == "enter" {
        [
            ("emphasized", PopupEasing::Emphasized),
            ("ease-out", PopupEasing::EaseOut),
            ("ease", PopupEasing::Ease),
            ("linear", PopupEasing::Linear),
        ]
    } else {
        [
            ("accelerate", PopupEasing::Accelerate),
            ("ease-in", PopupEasing::EaseIn),
            ("ease", PopupEasing::Ease),
            ("linear", PopupEasing::Linear),
        ]
    };
    let gap = |candidate: CubicBezier| -> f32 {
        (0..=16)
            .map(|step| {
                let x = step as f32 / 16.;
                (wanted.ease(x) - candidate.ease(x)).abs()
            })
            .sum()
    };
    offered
        .into_iter()
        .min_by(|(_, left), (_, right)| gap(bezier(*left)).total_cmp(&gap(bezier(*right))))
        .map(|(name, _)| name)
}

/// A CSS timing function: a keyword, or `cubic-bezier(x1, y1, x2, y2)`.
fn curve_of(raw: &str) -> Option<CubicBezier> {
    match raw {
        "linear" => Some(bezier(PopupEasing::Linear)),
        "ease" => Some(bezier(PopupEasing::Ease)),
        "ease-in" => Some(bezier(PopupEasing::EaseIn)),
        "ease-out" => Some(bezier(PopupEasing::EaseOut)),
        // The one name the Effect has no counterpart to: it eases both ends.
        "ease-in-out" => Some(CubicBezier(0.42, 0., 0.58, 1.)),
        _ => {
            let inner = raw.strip_prefix("cubic-bezier(")?.strip_suffix(')')?;
            let numbers: Vec<f32> = inner
                .split(',')
                .map(|number| number.trim().parse::<f32>())
                .collect::<Result<_, _>>()
                .ok()?;
            let [x1, y1, x2, y2] = numbers[..] else {
                return None;
            };
            ((0. ..=1.).contains(&x1) && (0. ..=1.).contains(&x2))
                .then_some(CubicBezier(x1, y1, x2, y2))
        }
    }
}

/// `value` within `min..=max`, on the grid of `step` that starts at `origin`, without the noise of
/// a float (`0.9299999` is `0.93`).
fn snap(value: f64, min: f64, max: f64, step: f64, origin: f64) -> f64 {
    let value = value.clamp(min, max);
    let snapped = ((value - origin) / step).round() * step + origin;
    (snapped.clamp(min, max) * 10_000.).round() / 10_000.
}

#[cfg(test)]
mod tests {
    use super::*;

    fn removed(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(id, raw)| ((*id).to_owned(), (*raw).to_owned()))
            .collect()
    }

    fn number(value: f64) -> ParameterValue {
        ParameterValue::Number(value)
    }

    #[test]
    fn there_are_forty_retired_keys_in_both_spellings() {
        let keys = retired_keys();
        assert_eq!(keys.len(), 40);
        let ids: BTreeSet<&str> = keys.iter().map(|(id, _)| id.as_str()).collect();
        let css: BTreeSet<&str> = keys.iter().map(|(_, css)| css.as_str()).collect();
        assert_eq!((ids.len(), css.len()), (40, 40));
        assert!(ids.contains("surfaces.common.animation.enter.preset"));
        assert!(ids.contains("surfaces.panel.animation.exit.scale"));
        assert!(css.contains("--popup-surface-enter-animation"));
        assert!(css.contains("--flyout-exit-easing"));
        assert!(css.contains("--overlay-enter-distance"));
        // Each one is a parameter the registry no longer declares, and still spelt as it was.
        for (id, css) in &keys {
            assert!(
                loof_registry::Registry.param(id).is_none(),
                "`{id}` is still in the registry"
            );
            assert!(
                loof_registry::Registry.by_alias(css).is_none(),
                "`{css}` is still an alias"
            );
        }
    }

    #[test]
    fn take_retired_removes_both_spellings_and_keeps_the_rest() {
        let mut values = removed(&[
            ("surfaces.common.animation.enter.duration", "240ms"),
            ("--flyout-exit-animation", "none"),
            ("surfaces.panel.frame.radius", "12px"),
            ("--panel-radius", "12px"),
        ]);
        let taken = take_retired(&mut values);
        assert_eq!(
            taken,
            removed(&[
                ("surfaces.common.animation.enter.duration", "240ms"),
                ("surfaces.flyout.animation.exit.preset", "none"),
            ])
        );
        assert_eq!(
            values,
            removed(&[
                ("surfaces.panel.frame.radius", "12px"),
                ("--panel-radius", "12px"),
            ])
        );
        // Nothing left to take: the migration is idempotent.
        assert!(take_retired(&mut values).is_empty());
    }

    #[test]
    fn a_theme_that_set_nothing_carries_nothing() {
        let carry = carry_over(&BTreeMap::new());
        assert!(carry.is_default(), "{carry:?}");
        assert!(carry.dropped.is_empty());
        // Values the Theme wrote at their default are no change either.
        let carry = carry_over(&removed(&[
            (
                "surfaces.common.animation.enter.preset",
                "popup-enter-zoom-center",
            ),
            ("surfaces.common.animation.enter.duration", "180ms"),
            (
                "surfaces.common.animation.enter.easing",
                "cubic-bezier(.2, .8, .2, 1)",
            ),
            ("surfaces.common.animation.exit.preset", "popup-exit-fade"),
            (
                "surfaces.common.animation.exit.easing",
                "cubic-bezier(.4, 0, 1, 1)",
            ),
            ("surfaces.common.animation.exit.scale", ".96"),
        ]));
        assert!(carry.is_default(), "{carry:?}");
    }

    #[test]
    fn the_common_values_become_the_settings_of_the_effect() {
        let carry = carry_over(&removed(&[
            (
                "surfaces.common.animation.enter.preset",
                "popup-enter-spring",
            ),
            ("surfaces.common.animation.enter.duration", "0.25s"),
            ("surfaces.common.animation.enter.easing", "ease-out"),
            ("surfaces.common.animation.enter.scale", "0.8"),
            ("surfaces.common.animation.enter.origin", "nearest-edge"),
            ("surfaces.common.animation.enter.distance", "49"),
            (
                "surfaces.common.animation.exit.preset",
                "popup-exit-zoom-center",
            ),
            ("surfaces.common.animation.exit.duration", "90"),
            ("surfaces.common.animation.exit.easing", "ease-in"),
            ("surfaces.common.animation.exit.scale", "0.9"),
        ]));
        // A spring of the Theme is, for the Effect, a zoom with a slide and a bounce of 3.5 % (the
        // default overshoot), on the Theme's curves, and its zoom out an exit of its own.
        let parameters = &carry.parameters;
        for (name, value) in [
            ("zoom-from", number(0.8)),
            ("zoom-end", number(0.6)),
            ("zoom-curve-x2", number(0.58)),
            ("slide", ParameterValue::Boolean(true)),
            // Snapped to the grid of 2 the Effect's travel has.
            ("slide-distance", text("50px")),
            ("slide-curve-x2", number(0.58)),
            ("bounce", ParameterValue::Boolean(true)),
            ("enter-duration", number(250.)),
            ("origin", text("trigger")),
            ("exit-mirror", ParameterValue::Boolean(false)),
            ("exit-zoom-from", number(0.9)),
            ("exit-zoom-curve-x1", number(0.42)),
            ("exit-fade-curve-x1", number(0.42)),
            ("exit-duration", number(90.)),
        ] {
            assert_eq!(parameters.get(name), Some(&value), "{name}");
        }
        for gone in [
            "enter-bounce",
            "enter-scale",
            "enter-easing",
            "distance",
            "exit",
            "exit-easing",
            "exit-scale",
            "bounce-overshoot",
        ] {
            assert!(!parameters.contains_key(gone), "{gone}");
        }
        assert_eq!(carry.kinds.len(), 3);
        assert!(carry.dropped.is_empty(), "{:?}", carry.dropped);
    }

    #[test]
    fn every_preset_the_theme_had_has_a_keyword() {
        for (raw, enter) in [
            ("none", "none"),
            ("popup-enter-fade", "fade"),
            ("popup-enter-zoom-center", "zoom"),
            ("popup-enter-grow-trigger", "grow"),
            ("popup-enter-spring", "spring"),
            ("popup-enter-slide-trigger", "slide"),
            // Retired: they played as a fade.
            ("popup-enter-radial-reveal", "fade"),
            ("popup-enter-envelope", "fade"),
            ("popup-enter-genie", "fade"),
        ] {
            assert_eq!(preset("enter", raw), Some(enter), "{raw}");
        }
        for (raw, exit) in [
            ("none", "none"),
            ("popup-exit-fade", "fade"),
            ("popup-exit-zoom-center", "zoom"),
            // An exit that named an entrance plays as the closest exit.
            ("popup-enter-grow-trigger", "zoom"),
            ("popup-enter-slide-trigger", "fade"),
        ] {
            assert_eq!(preset("exit", raw), Some(exit), "{raw}");
        }
        assert_eq!(preset("enter", "popup-enter-cartwheel"), None);
    }

    #[test]
    fn a_curve_becomes_the_nearest_the_effect_offers() {
        // The two the Theme defaulted to are the Effect's defaults.
        assert_eq!(
            easing("enter", "cubic-bezier(.2, .8, .2, 1)"),
            Some("emphasized")
        );
        assert_eq!(
            easing("exit", "cubic-bezier(.4, 0, 1, 1)"),
            Some("accelerate")
        );
        // The CSS names the Theme offered are the Effect's.
        for (raw, enter, exit) in [
            ("linear", "linear", "linear"),
            ("ease", "ease", "ease"),
            ("ease-out", "ease-out", "ease"),
        ] {
            assert_eq!(easing("enter", raw), Some(enter), "{raw}");
            assert_eq!(easing("exit", raw), Some(exit), "{raw}");
        }
        // A curve of the user's own is carried to the nearest: a gentle ease-out is still an ease-out,
        // a straight diagonal a linear.
        assert_eq!(
            easing("enter", "cubic-bezier(0, 0, 0.5, 1)"),
            Some("ease-out")
        );
        assert_eq!(
            easing("enter", "cubic-bezier(.3, .3, .7, .7)"),
            Some("linear")
        );
        // Not a curve at all: nothing to carry.
        assert_eq!(easing("enter", "bounce"), None);
        assert_eq!(easing("enter", "cubic-bezier(2, 0, 1)"), None);
    }

    #[test]
    fn a_presentation_that_neither_enters_nor_leaves_leaves_the_scope() {
        let carry = carry_over(&removed(&[
            ("surfaces.overlay.animation.enter.preset", "none"),
            ("surfaces.overlay.animation.exit.preset", "none"),
            // Only one of the two is `none`: it stays animated, and its own value is dropped.
            ("surfaces.panel.animation.enter.preset", "none"),
        ]));
        assert_eq!(
            carry.kinds,
            BTreeSet::from([PresentationKind::Flyout, PresentationKind::Panel])
        );
        assert!(carry.parameters.is_empty());
        assert_eq!(carry.dropped.len(), 1, "{:?}", carry.dropped);
        assert!(carry.dropped[0].contains("surfaces.panel.animation.enter.preset"));
    }

    #[test]
    fn everything_still_when_the_common_enter_and_exit_are_none() {
        let carry = carry_over(&removed(&[
            ("surfaces.common.animation.enter.preset", "none"),
            ("surfaces.common.animation.exit.preset", "none"),
            // The Flyout brought its own back.
            ("surfaces.flyout.animation.enter.preset", "popup-enter-fade"),
        ]));
        assert_eq!(carry.kinds, BTreeSet::from([PresentationKind::Flyout]));
        // No zoom, no slide, no fade: the entrance of `none`, and an exit with nothing on.
        let off = ParameterValue::Boolean(false);
        for name in ["zoom", "fade", "exit-mirror", "exit-zoom", "exit-fade"] {
            assert_eq!(carry.parameters.get(name), Some(&off), "{name}");
        }
        assert_eq!(carry.parameters.get("enter"), None);
        assert_eq!(carry.parameters.get("exit"), None);
        // Its fade is a difference from the common `none`, which cannot be told apart.
        assert_eq!(carry.dropped.len(), 1, "{:?}", carry.dropped);
    }

    #[test]
    fn a_presentation_override_is_dropped_with_a_line_and_a_reference_is_not_one() {
        let carry = carry_over(&removed(&[
            ("surfaces.common.animation.enter.duration", "300ms"),
            // The Flyout is slower: dropped.
            ("surfaces.flyout.animation.enter.duration", "500ms"),
            // The Panel follows the common value, as a reference or as the same literal: not one.
            (
                "surfaces.panel.animation.enter.duration",
                "{surfaces.common.animation.enter.duration}",
            ),
            ("surfaces.overlay.animation.enter.duration", "300"),
        ]));
        assert_eq!(carry.parameters.get("enter-duration"), Some(&number(300.)));
        assert_eq!(carry.dropped.len(), 1, "{:?}", carry.dropped);
        assert!(carry.dropped[0].contains("surfaces.flyout.animation.enter.duration"));
    }

    #[test]
    fn a_value_the_effect_cannot_hold_is_reported_and_left_to_the_default() {
        let carry = carry_over(&removed(&[
            ("surfaces.common.animation.enter.duration", "calc(2 * 90ms)"),
            (
                "surfaces.common.animation.enter.preset",
                "popup-enter-wobble",
            ),
        ]));
        assert!(carry.parameters.is_empty());
        assert_eq!(carry.dropped.len(), 2, "{:?}", carry.dropped);
    }

    #[test]
    fn numbers_snap_onto_the_grid_of_the_parameter() {
        assert_eq!(snap(185., 0., 1_000., 10., 0.), 190.);
        assert_eq!(snap(5_000., 0., 1_000., 10., 0.), 1_000.);
        assert_eq!(snap(0.934, 0.5, 1., 0.01, 0.5), 0.93);
        assert_eq!(snap(0.2, 0.5, 1., 0.01, 0.5), 0.5);
        assert_eq!(snap(33., 0., 240., 2., 0.), 34.);
    }
}
