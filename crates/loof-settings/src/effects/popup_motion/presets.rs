//! The presets of Popup motion: nine ways to fill the components of an act. A preset is an
//! accelerator of the tab it is in (owner's recipe of 10 Dec):
//!
//! - on `Entrance`, it switches the components it uses on, the others off, and fills their ranges,
//!   their curves and their values, the origin and the entrance's duration; the exit is not touched;
//! - on `Exit`, it fills the exit's own components with its act as an exit (its entrance played
//!   backwards, as `Mirror the entrance` turned off would) and the exit's duration, and turns
//!   `Mirror the entrance` off.
//!
//! Nothing else: a preset is not stored, only the values it writes are, and every one of them stays a
//! setting of the page (owner's decision of 4 Dec: presets are only sets of values).
//!
//! The row of presets is a row of animated cards: each plays the act of its tab on a small
//! Presentation. The preset whose every value is what the page writes for that act is shown selected;
//! none is while the exit mirrors the entrance.

use gpui::{AnyElement, App, Entity, Window, prelude::*};
use loof_gpui_kit::playback::Playhead;
use loof_gpui_kit::preview_cards::{PREVIEW_HEIGHT, PreviewCards, PreviewChoice};
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_settings_model::effects::{EffectInfo, json_number};
use loof_settings_model::theme_effects::ParamWrites;
use loof_style::popup_score::{Act, Frame, Score};
use serde_json::Value;

use super::scene::{self, Scene};
use super::{CURVE_ENDS, Component, DefKind, Phase, Values, def, put};
use crate::app::Shell;

/// The tempo curves the presets use: the soft landing of Settings, `ease`, `ease-out`, linear.
const EMPHASIZED: [f64; 4] = [0.2, 0.8, 0.2, 1.];
const EASE: [f64; 4] = [0.25, 0.1, 0.25, 1.];
const EASE_OUT: [f64; 4] = [0., 0., 0.58, 1.];
const LINEAR: [f64; 4] = [0., 0., 1., 1.];

/// What a preset sets.
#[derive(Clone, Copy, Debug)]
struct Recipe {
    /// `None`: the origin is left as it is.
    origin: Option<&'static str>,
    /// The durations of the entrance and of the exit, ms; `None` leaves them.
    durations: Option<(f64, f64)>,
    /// The tempo of its components.
    curve: [f64; 4],
    /// The components it switches on, each over the whole entrance.
    on: &'static [Component],
    /// Its values, without the prefix of the act.
    values: &'static [(&'static str, f64)],
}

/// A preset of the row.
#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    recipe: Recipe,
}

const fn preset(id: &'static str, label: &'static str, recipe: Recipe) -> Preset {
    Preset { id, label, recipe }
}

/// The presets, in the order of the row: those of version 2, in the terms of the score.
pub const PRESETS: [Preset; 9] = {
    use Component::*;
    [
        preset(
            "none",
            "None",
            Recipe {
                origin: None,
                durations: None,
                curve: EMPHASIZED,
                on: &[],
                values: &[],
            },
        ),
        preset(
            "zoom",
            "Zoom",
            Recipe {
                origin: Some("center"),
                durations: Some((180., 140.)),
                curve: EMPHASIZED,
                on: &[Zoom, Fade],
                values: &[("zoom-from", 0.92)],
            },
        ),
        preset(
            "magic-lamp",
            "Magic lamp",
            Recipe {
                origin: Some("trigger"),
                durations: Some((300., 250.)),
                curve: EASE,
                on: &[Funnel],
                values: &[
                    ("funnel-neck", 0.),
                    ("funnel-travel", 100.),
                    ("funnel-sides-x1", 0.55),
                    ("funnel-sides-y1", 0.06),
                    ("funnel-sides-x2", 0.68),
                    ("funnel-sides-y2", 0.19),
                    ("funnel-bend-end", 0.25),
                    ("funnel-slide-start", 0.25),
                ],
            },
        ),
        preset(
            "spiral",
            "Spiral",
            Recipe {
                origin: Some("cursor"),
                durations: Some((600., 400.)),
                curve: EASE_OUT,
                on: &[Zoom, Rotation],
                values: &[
                    ("zoom-from", 0.),
                    ("rotation-angle", 0.),
                    ("rotation-turns", 2.),
                ],
            },
        ),
        preset(
            "glide",
            "Glide",
            Recipe {
                origin: Some("center"),
                durations: Some((350., 250.)),
                curve: EMPHASIZED,
                on: &[Zoom, Fade, Tilt],
                values: &[("zoom-from", 0.85), ("tilt-x", -60.), ("tilt-y", 0.)],
            },
        ),
        preset(
            "rotate-in",
            "Rotate in",
            Recipe {
                origin: Some("trigger"),
                durations: Some((350., 250.)),
                curve: EMPHASIZED,
                on: &[Fade, Tilt],
                values: &[("tilt-x", 0.), ("tilt-y", 80.)],
            },
        ),
        preset(
            "dream",
            "Dream",
            Recipe {
                origin: None,
                durations: Some((450., 350.)),
                curve: LINEAR,
                on: &[Fade, Waves],
                values: &[
                    ("waves-amplitude", 14.),
                    ("waves-count", 2.),
                    ("waves-speed", 1.),
                ],
            },
        ),
        preset(
            "roll-up",
            "Roll up",
            Recipe {
                origin: Some("trigger"),
                durations: Some((300., 250.)),
                curve: EASE_OUT,
                on: &[Funnel],
                values: &[
                    ("funnel-neck", 100.),
                    ("funnel-travel", 100.),
                    ("funnel-slide-start", 0.),
                ],
            },
        ),
        preset(
            "folds",
            "Folds",
            Recipe {
                origin: Some("trigger"),
                durations: Some((400., 300.)),
                curve: EASE_OUT,
                on: &[Folds],
                values: &[("folds-count", 5.), ("folds-depth", 0.3)],
            },
        ),
    ]
};

/// `number` written for the parameter `name`, in the form its kind keeps (`14px` for a length).
fn written(name: &str, number: f64) -> Value {
    match def(name).map(|def| &def.kind) {
        Some(DefKind::Length(_)) => Value::String(format!(
            "{}px",
            loof_settings_model::effects::format_number(number)
        )),
        _ => json_number(number),
    }
}

impl Preset {
    /// Every value the preset writes on the tab `phase`, by parameter name.
    pub fn fills(&self, phase: Phase) -> Vec<(String, Value)> {
        let recipe = &self.recipe;
        let mut fills = Vec::new();
        match phase {
            Phase::Entrance => {
                if let Some(origin) = recipe.origin {
                    fills.push(("origin".to_owned(), Value::String(origin.to_owned())));
                }
                if let Some((enter, _)) = recipe.durations {
                    fills.push(("enter-duration".to_owned(), json_number(enter)));
                }
            }
            Phase::Exit => {
                if let Some((_, exit)) = recipe.durations {
                    fills.push(("exit-duration".to_owned(), json_number(exit)));
                }
                fills.push(("exit-mirror".to_owned(), Value::Bool(false)));
            }
        }
        // Each component over the whole act: played backwards, its range stays the whole act and
        // its curve is turned (`Span::mirrored`).
        let curve = match phase {
            Phase::Entrance => recipe.curve,
            Phase::Exit => {
                let [x1, y1, x2, y2] = recipe.curve;
                [1. - x2, 1. - y2, 1. - x1, 1. - y1]
            }
        };
        for component in Component::ALL {
            let stem = component.word();
            let on = recipe.on.contains(&component);
            fills.push((phase.name(stem), Value::Bool(on)));
            if !on {
                continue;
            }
            fills.push((phase.name(&format!("{stem}-start")), json_number(0.)));
            fills.push((phase.name(&format!("{stem}-end")), json_number(1.)));
            if component.curved() {
                for (end, value) in CURVE_ENDS.iter().zip(curve) {
                    fills.push((
                        phase.name(&format!("{stem}-curve-{end}")),
                        json_number(value),
                    ));
                }
            }
        }
        for (name, number) in recipe.values {
            fills.push((phase.name(name), written(name, *number)));
        }
        fills
    }

    /// The score of the page with this preset applied on the tab `phase`.
    pub fn score(&self, page: &Values, phase: Phase) -> Score {
        let fills = self.fills(phase);
        page.with(&fills).score()
    }
}

/// Does `values` write what `fill` says for `name`?
fn holds(values: &Values, name: &str, fill: &Value) -> bool {
    match fill {
        Value::Bool(on) => values.switch(name) == *on,
        Value::String(word)
            if def(name).is_some_and(|def| matches!(def.kind, DefKind::Choice(_))) =>
        {
            values.word(name) == *word
        }
        other => {
            let wanted = super::numeric(values.effect.param(name), other).unwrap_or(f64::NAN);
            (values.number(name) - wanted).abs() < 1e-6
        }
    }
}

/// The preset whose every value is what `values` writes for the act `phase`, if there is one; none
/// while the exit mirrors the entrance.
pub fn current(values: &Values, phase: Phase) -> Option<&'static Preset> {
    if phase == Phase::Exit && values.mirrored() {
        return None;
    }
    PRESETS.iter().find(|preset| {
        preset
            .fills(phase)
            .iter()
            .all(|(name, fill)| holds(values, name, fill))
    })
}

/// Writes `preset` into the draft, as the tab `phase` applies it.
pub(crate) fn apply(
    draft: &mut impl ParamWrites,
    effect: &EffectInfo,
    surface: Option<&str>,
    preset: &Preset,
    phase: Phase,
) {
    for (name, fill) in preset.fills(phase) {
        let value = match (&fill, effect.param(&name)) {
            // A number on the step of its parameter.
            (Value::Number(_), Some(spec)) => spec
                .numeric_value(&fill)
                .map_or(fill.clone(), |number| spec.write_number(number)),
            _ => fill,
        };
        put(draft, effect, surface, &name, value);
    }
}

// ---------------------------------------------------------------------------------------------
// The cards
// ---------------------------------------------------------------------------------------------

/// The trigger is pressed and the popup has not shown yet, or the popup stands open before it
/// leaves, ms.
const LEAD_MS: f32 = 350.;
/// The popup stays open after its entrance.
const HOLD_MS: f32 = 450.;
/// The place stays empty after the exit, then the popup comes back over [`RETURN_MS`].
const GONE_MS: f32 = 450.;
const RETURN_MS: f32 = 200.;

/// The length of the demonstration of the act `phase` of `score`: the entrance comes in and holds;
/// the exit leaves, the place stays empty, the popup comes back. Zero when the act does not move.
pub fn demo_ms(score: &Score, phase: Phase) -> f32 {
    match phase {
        Phase::Entrance if score.enters() => LEAD_MS + score.enter_ms + HOLD_MS,
        Phase::Exit if score.exits() => LEAD_MS + score.exit_ms + GONE_MS + RETURN_MS,
        _ => 0.,
    }
}

/// What a card of the tab `phase` draws `ms` into its demonstration of `score` on `scene`: the act
/// and its frame (`None` while the popup is not there), and whether the trigger is being used.
fn frame_at(scene: &Scene, score: &Score, phase: Phase, ms: f32) -> (Option<(Phase, Frame)>, bool) {
    let progress = |since: f32, length: f32| {
        if length <= 0. {
            1.
        } else {
            (since / length).clamp(0., 1.)
        }
    };
    match phase {
        Phase::Entrance => {
            let open = LEAD_MS + score.enter_ms;
            if ms < LEAD_MS {
                (None, false)
            } else {
                let at = progress(ms - LEAD_MS, score.enter_ms);
                (
                    Some((Phase::Entrance, played(scene, score, Phase::Entrance, at))),
                    ms < open,
                )
            }
        }
        Phase::Exit => {
            let gone = LEAD_MS + score.exit_ms;
            let back = gone + GONE_MS;
            if ms < LEAD_MS {
                (Some((Phase::Entrance, Frame::REST)), false)
            } else if ms < gone || (score.exit_ms <= 0. && ms < back) {
                let at = progress(ms - LEAD_MS, score.exit_ms);
                (
                    Some((Phase::Exit, played(scene, score, Phase::Exit, at))),
                    false,
                )
            } else if ms < back {
                (None, false)
            } else {
                let mut frame = Frame::REST;
                frame.pose.opacity = progress(ms - back, RETURN_MS);
                (Some((Phase::Entrance, frame)), false)
            }
        }
    }
}

/// The frame of `phase` of `score` at `at`, with the slide of the scene.
pub fn played(scene: &Scene, score: &Score, phase: Phase, at: f32) -> Frame {
    let act = act_of(score, phase);
    let shift = scene.shift(&act, scene.origin(score.origin));
    match phase {
        Phase::Entrance => act.entering(at, shift),
        Phase::Exit => act.leaving(at, shift),
    }
}

/// The act `phase` of `score` as it plays.
pub fn act_of(score: &Score, phase: Phase) -> Act {
    match phase {
        Phase::Entrance => score.enter,
        Phase::Exit => score.exit_act(),
    }
}

/// The card of the act `phase` of `score` at `head`. Still, it outlines where the act starts (the
/// entrance) or ends (the exit).
fn card(score: &Score, phase: Phase, head: Playhead, t: &Tokens) -> AnyElement {
    let scene = Scene::CARD;
    match head {
        Playhead::Playing(elapsed) => {
            let (frame, pressed) = frame_at(&scene, score, phase, elapsed.as_secs_f32() * 1_000.);
            let shape = frame.map(|(phase, frame)| {
                scene::shape(&scene, &act_of(score, phase), frame, score.origin)
            });
            scene::element(&scene, shape, None, pressed, t)
        }
        Playhead::Rest => {
            let (moves, far) = match phase {
                Phase::Entrance => (score.enters(), played(&scene, score, Phase::Entrance, 0.)),
                Phase::Exit => (score.exits(), played(&scene, score, Phase::Exit, 1.)),
            };
            let act = act_of(score, phase);
            let ghost = moves
                .then(|| scene::ghost(&scene, &act, far, score.origin))
                .flatten();
            let rest = scene::shape(&scene, &score.enter, Frame::REST, score.origin);
            scene::element(&scene, Some(rest), ghost, false, t)
        }
        Playhead::Reduced => {
            let rest = scene::shape(&scene, &score.enter, Frame::REST, score.origin);
            scene::element(&scene, Some(rest), None, false, t)
        }
    }
}

/// The row of presets of the tab `phase`: a card each, played at the numbers of the page, the one
/// that matches what is written for that act chosen. A pick writes the preset (`apply`) and replays
/// the preview, even when nothing changed.
pub fn row(
    effect: &EffectInfo,
    values: &Values,
    entity: &Entity<Shell>,
    surface: Option<&str>,
    reduced: bool,
    phase: Phase,
) -> AnyElement {
    let scores: Vec<Score> = PRESETS
        .iter()
        .map(|preset| preset.score(values, phase))
        .collect();
    let content = scores.clone();
    let id = match phase {
        Phase::Entrance => "fx-presets-popup-motion",
        Phase::Exit => "fx-presets-popup-motion-exit",
    };
    let mut cards = PreviewCards::new(
        id,
        move |index, head, _window: &mut Window, cx: &mut App| {
            let t = tokens(cx);
            match content.get(index) {
                Some(score) => card(score, phase, head, &t),
                None => gpui::div().into_any_element(),
            }
        },
    )
    .reduced(reduced)
    .preview_height(PREVIEW_HEIGHT)
    .replay(token(&values.score()));
    if let Some(preset) = current(values, phase) {
        cards = cards.selected(preset.id);
    }
    for (preset, score) in PRESETS.iter().zip(&scores) {
        cards = cards.choice(
            PreviewChoice::new(preset.id, preset.label).demo(demo_ms(score, phase).round() as u32),
        );
    }
    let (entity, effect, surface) = (entity.clone(), effect.clone(), surface.map(str::to_owned));
    cards
        .on_select(move |picked, _, cx| {
            let Some(preset) = PRESETS.iter().find(|preset| preset.id == picked.as_ref()) else {
                return;
            };
            let (effect, surface) = (effect.clone(), surface.clone());
            entity.update(cx, |shell, cx| {
                // The preview plays the act again from its start, even when the preset was
                // already the one written.
                shell.carve.options.motion.replay =
                    shell.carve.options.motion.replay.wrapping_add(1);
                shell.edit_effects(cx, |draft| {
                    apply(draft, &effect, surface.as_deref(), preset, phase)
                });
                cx.notify();
            });
        })
        .into_any_element()
}

/// A value that changes when `score` does: the previews that play it replay then.
pub fn token(score: &Score) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    format!("{score:?}").hash(&mut hasher);
    hasher.finish()
}
