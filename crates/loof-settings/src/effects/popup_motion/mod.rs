//! The page of the Effect Popup motion (`gloof-surface-motion`, version 3).
//!
//! An entrance and an exit are each a set of nine components (zoom, slide, fade, bounce, funnel,
//! rotation, tilt, waves, folds), every one switched on or off, on its own range of the time and,
//! except the bounce and the waves, on its own curve ([`loof_style::popup_score`]). The exit plays the
//! entrance backwards while `exit-mirror` is on; off, it has components of its own (`exit-` ids).
//!
//! The page follows the mockup frozen with the owner on 4 Dec ("v3, origin in a modal"):
//!
//! ```text
//! Entrance | Exit                                              tabs; Exit opens on Mirror the entrance
//! Presets      [None] [Zoom] [Magic lamp] [Spiral] …           nine cards, a preset fills its tab's act
//! ┌ preview ─────┐ ┌ components ────┐ ┌ selected component ─┐
//! │  the popup   │ │ ◉ Zoom  0–100% │ │ Starting size  ──●── │
//! │ ▶ ──●── 40 % │ │ ○ Slide        │ │ Curve (its handles)  │
//! │ Origin: …  ⌖ │ │ ◉ Fade  0–100% │ │                      │
//! │ Duration ──● │ │ …              │ │                      │
//! └──────────────┘ └────────────────┘ └──────────────────────┘
//! Timeline     0 %  25 %  50 %  75 %  100 %                    a track per component on
//! ```
//!
//! | Module         | Content                                                           |
//! | -------------- | ----------------------------------------------------------------- |
//! | `mod.rs`       | the parameters, the score read from them, the writes              |
//! | `presets`      | the nine presets of each act and their row of cards               |
//! | `scene`        | a popup drawn at a frame of the score, on a card or on the preview |
//! | `player`       | the preview: play, the time in %, the scene                       |
//! | `page`         | the page in Carve: tabs, list, pane, origin modal                 |
//! | `curve`        | a curve edited by its handles                                     |
//! | `timeline`     | the ranges of the components, dragged by their ends               |

use std::sync::OnceLock;

use loof_settings_model::effects::{Assignment, EffectInfo, ParamSpec};
use loof_settings_model::theme_effects::ParamWrites;
use loof_style::popup_score::{Act, Origin, Score, Span};
use loof_style::popup_warp::Deform;
use serde_json::Value;

mod curve;
mod origin_modal;
mod page;
mod player;
pub(crate) mod presets;
pub(crate) mod scene;
mod timeline;

pub(crate) use page::Ui;

/// The identifier of the Effect.
pub const EFFECT: &str = "gloof-surface-motion";

// ---------------------------------------------------------------------------------------------
// Components and acts
// ---------------------------------------------------------------------------------------------

/// A component of an act, in the order of the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Component {
    #[default]
    Zoom,
    Slide,
    Fade,
    Bounce,
    Funnel,
    Rotation,
    Tilt,
    Waves,
    Folds,
}

impl Component {
    pub const ALL: [Self; 9] = [
        Self::Zoom,
        Self::Slide,
        Self::Fade,
        Self::Bounce,
        Self::Funnel,
        Self::Rotation,
        Self::Tilt,
        Self::Waves,
        Self::Folds,
    ];

    /// Its switch, and the stem of its other parameters (`zoom-start`).
    pub const fn word(self) -> &'static str {
        match self {
            Self::Zoom => "zoom",
            Self::Slide => "slide",
            Self::Fade => "fade",
            Self::Bounce => "bounce",
            Self::Funnel => "funnel",
            Self::Rotation => "rotation",
            Self::Tilt => "tilt",
            Self::Waves => "waves",
            Self::Folds => "folds",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Zoom => "Zoom",
            Self::Slide => "Slide",
            Self::Fade => "Fade",
            Self::Bounce => "Bounce",
            Self::Funnel => "Funnel",
            Self::Rotation => "Rotation",
            Self::Tilt => "Tilt",
            Self::Waves => "Waves",
            Self::Folds => "Folds",
        }
    }

    /// Does it play on a curve of its own? The bounce and the waves have their own rhythm.
    pub const fn curved(self) -> bool {
        !matches!(self, Self::Bounce | Self::Waves)
    }

    /// Is it on when nothing is written?
    const fn on_by_default(self) -> bool {
        matches!(self, Self::Zoom | Self::Fade)
    }

    /// Where its range starts when nothing is written: the bounce settles at the end.
    const fn default_start(self) -> f64 {
        match self {
            Self::Bounce => 0.6,
            _ => 0.,
        }
    }

    /// Its values that are rows of the pane, without the prefix of the act. The four numbers of the
    /// funnel's sides are a curve of the pane, its two events are on the timeline.
    pub const fn rows(self) -> &'static [&'static str] {
        match self {
            Self::Zoom => &["zoom-from"],
            Self::Slide => &["slide-distance"],
            Self::Fade => &[],
            Self::Bounce => &["bounce-overshoot"],
            Self::Funnel => &["funnel-neck", "funnel-travel"],
            Self::Rotation => &["rotation-angle", "rotation-turns"],
            Self::Tilt => &["tilt-x", "tilt-y", "tilt-perspective"],
            Self::Waves => &["waves-amplitude", "waves-count", "waves-speed"],
            Self::Folds => &["folds-count", "folds-depth"],
        }
    }

    /// Every value of it, rows or not.
    pub fn values(self) -> impl Iterator<Item = &'static str> {
        VALUES
            .iter()
            .filter(move |value| value.component == self)
            .map(|value| value.name)
    }

    /// Its span in `act`.
    pub fn span(self, act: &Act) -> Span {
        match self {
            Self::Zoom => act.zoom,
            Self::Slide => act.slide,
            Self::Fade => act.fade,
            Self::Bounce => act.bounce,
            Self::Funnel => act.funnel,
            Self::Rotation => act.rotation,
            Self::Tilt => act.tilt,
            Self::Waves => act.waves,
            Self::Folds => act.folds,
        }
    }

    fn span_mut(self, act: &mut Act) -> &mut Span {
        match self {
            Self::Zoom => &mut act.zoom,
            Self::Slide => &mut act.slide,
            Self::Fade => &mut act.fade,
            Self::Bounce => &mut act.bounce,
            Self::Funnel => &mut act.funnel,
            Self::Rotation => &mut act.rotation,
            Self::Tilt => &mut act.tilt,
            Self::Waves => &mut act.waves,
            Self::Folds => &mut act.folds,
        }
    }
}

/// The act a parameter belongs to: no prefix for the entrance, `exit-` for the exit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Phase {
    #[default]
    Entrance,
    Exit,
}

impl Phase {
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Entrance => "",
            Self::Exit => "exit-",
        }
    }

    /// The parameter `stem` of this act (`exit-zoom-start`).
    pub fn name(self, stem: &str) -> String {
        format!("{}{stem}", self.prefix())
    }

    /// Its duration.
    pub const fn duration(self) -> &'static str {
        match self {
            Self::Entrance => "enter-duration",
            Self::Exit => "exit-duration",
        }
    }
}

/// The four ends of a curve, in the order of their parameters.
pub const CURVE_ENDS: [&str; 4] = ["x1", "y1", "x2", "y2"];

// ---------------------------------------------------------------------------------------------
// The parameters (manifest 3.0.0)
// ---------------------------------------------------------------------------------------------

/// A value of a component: its stem, whether it is a length (`32px`), its default and its bounds.
#[derive(Clone, Copy, Debug)]
struct Value3 {
    component: Component,
    name: &'static str,
    length: bool,
    default: f64,
    min: f64,
    max: f64,
    step: f64,
}

const fn value3(
    component: Component,
    name: &'static str,
    length: bool,
    default: f64,
    (min, max, step): (f64, f64, f64),
) -> Value3 {
    Value3 {
        component,
        name,
        length,
        default,
        min,
        max,
        step,
    }
}

/// The values of the components, as the manifest declares them (without the prefix of the act).
const VALUES: [Value3; 21] = {
    use Component::*;
    [
        value3(Zoom, "zoom-from", false, 0.92, (0., 1., 0.01)),
        value3(Slide, "slide-distance", true, 32., (0., 240., 2.)),
        value3(Bounce, "bounce-overshoot", false, 3.5, (0., 10., 0.5)),
        value3(Funnel, "funnel-neck", false, 8., (0., 100., 1.)),
        value3(Funnel, "funnel-travel", false, 100., (0., 100., 5.)),
        value3(Funnel, "funnel-sides-x1", false, 0.45, (0., 1., 0.01)),
        value3(Funnel, "funnel-sides-y1", false, 0., (0., 1., 0.01)),
        value3(Funnel, "funnel-sides-x2", false, 0.55, (0., 1., 0.01)),
        value3(Funnel, "funnel-sides-y2", false, 1., (0., 1., 0.01)),
        value3(Funnel, "funnel-bend-end", false, 0.5, (0.05, 1., 0.05)),
        value3(Funnel, "funnel-slide-start", false, 0.4, (0., 0.95, 0.05)),
        value3(Rotation, "rotation-angle", false, 90., (-180., 180., 5.)),
        value3(Rotation, "rotation-turns", false, 0., (-3., 3., 0.25)),
        value3(Tilt, "tilt-x", false, 45., (-90., 90., 5.)),
        value3(Tilt, "tilt-y", false, 0., (-90., 90., 5.)),
        value3(Tilt, "tilt-perspective", true, 800., (200., 2_000., 50.)),
        value3(Waves, "waves-amplitude", true, 12., (0., 60., 1.)),
        value3(Waves, "waves-count", false, 2., (0., 6., 0.5)),
        value3(Waves, "waves-speed", false, 1., (0., 4., 0.25)),
        value3(Folds, "folds-count", false, 4., (0., 12., 1.)),
        value3(Folds, "folds-depth", false, 0.3, (0., 1., 0.05)),
    ]
};

/// The default of a curve's end and its bounds: x between 0 and 1, y between -1 and 2.
const CURVE_DEFAULTS: [(f64, f64, f64); 4] =
    [(0.2, 0., 1.), (0.8, -1., 2.), (0.2, 0., 1.), (1., -1., 2.)];

/// What a parameter holds.
#[derive(Clone, Debug, PartialEq)]
pub enum DefKind {
    Switch(bool),
    Number(f64),
    Length(f64),
    Choice(&'static str),
}

/// A parameter of the manifest 3.0.0: its name, its kind and default, its bounds and step.
#[derive(Clone, Debug, PartialEq)]
pub struct Def {
    pub name: String,
    pub kind: DefKind,
    pub bounds: Option<(f64, f64, f64)>,
}

impl Def {
    fn number(name: String, default: f64, bounds: (f64, f64, f64)) -> Self {
        Self {
            name,
            kind: DefKind::Number(default),
            bounds: Some(bounds),
        }
    }

    /// Its default as a number (a switch is 0 or 1).
    pub fn default_number(&self) -> f64 {
        match self.kind {
            DefKind::Number(value) | DefKind::Length(value) => value,
            DefKind::Switch(on) => f64::from(u8::from(on)),
            DefKind::Choice(_) => 0.,
        }
    }
}

/// The origins of the Effect, in the order of the manifest.
pub const ORIGINS: [&str; 11] = [
    "trigger",
    "cursor",
    "top-left",
    "top",
    "top-right",
    "left",
    "center",
    "right",
    "bottom-left",
    "bottom",
    "bottom-right",
];

/// Every parameter of the manifest 3.0.0 (156), in its order.
pub fn manifest() -> &'static [Def] {
    static MANIFEST: OnceLock<Vec<Def>> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        let mut defs = vec![
            Def {
                name: "origin".into(),
                kind: DefKind::Choice("center"),
                bounds: None,
            },
            Def::number("enter-duration".into(), 180., (0., 1_200., 10.)),
            Def::number("exit-duration".into(), 140., (0., 1_200., 10.)),
            Def {
                name: "exit-mirror".into(),
                kind: DefKind::Switch(true),
                bounds: None,
            },
        ];
        for phase in [Phase::Entrance, Phase::Exit] {
            for component in Component::ALL {
                let stem = component.word();
                defs.push(Def {
                    name: phase.name(stem),
                    kind: DefKind::Switch(component.on_by_default()),
                    bounds: None,
                });
                defs.push(Def::number(
                    phase.name(&format!("{stem}-start")),
                    component.default_start(),
                    (0., 1., 0.01),
                ));
                defs.push(Def::number(
                    phase.name(&format!("{stem}-end")),
                    1.,
                    (0., 1., 0.01),
                ));
                if component.curved() {
                    for (end, (default, min, max)) in CURVE_ENDS.iter().zip(CURVE_DEFAULTS) {
                        defs.push(Def::number(
                            phase.name(&format!("{stem}-curve-{end}")),
                            default,
                            (min, max, 0.01),
                        ));
                    }
                }
            }
            for value in VALUES {
                defs.push(Def {
                    name: phase.name(value.name),
                    kind: if value.length {
                        DefKind::Length(value.default)
                    } else {
                        DefKind::Number(value.default)
                    },
                    bounds: Some((value.min, value.max, value.step)),
                });
            }
        }
        defs
    })
}

/// The parameter `name` of the manifest.
pub fn def(name: &str) -> Option<&'static Def> {
    manifest().iter().find(|def| def.name == name)
}

// ---------------------------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------------------------

/// The values the page reads: what is written for the Effect at its level, with `over` (a preset
/// being tried) in front, and the manifest's default for what is not there.
pub struct Values<'a> {
    pub effect: &'a EffectInfo,
    pub assignment: &'a Assignment,
    pub surface: Option<&'a str>,
    pub over: &'a [(String, Value)],
}

impl<'a> Values<'a> {
    pub fn new(
        effect: &'a EffectInfo,
        assignment: &'a Assignment,
        surface: Option<&'a str>,
    ) -> Self {
        Self {
            effect,
            assignment,
            surface,
            over: &[],
        }
    }

    /// The same values with `over` in front.
    pub fn with(&self, over: &'a [(String, Value)]) -> Self {
        Self {
            effect: self.effect,
            assignment: self.assignment,
            surface: self.surface,
            over,
        }
    }

    fn spec(&self, name: &str) -> Option<&'a ParamSpec> {
        self.effect.param(name)
    }

    fn raw(&self, name: &str) -> Option<Value> {
        if let Some((_, value)) = self.over.iter().find(|(named, _)| named == name) {
            return Some(value.clone());
        }
        self.spec(name)
            .map(|spec| self.assignment.value_of(self.surface, spec))
    }

    /// A number, held in the bounds of the manifest; its default when unreadable.
    pub fn number(&self, name: &str) -> f64 {
        let def = def(name);
        let read = self
            .raw(name)
            .and_then(|value| numeric(self.spec(name), &value));
        let number = read.unwrap_or_else(|| def.map_or(0., Def::default_number));
        match def.and_then(|def| def.bounds) {
            Some((min, max, _)) => number.clamp(min, max),
            None => number,
        }
    }

    fn amount(&self, name: &str) -> f32 {
        self.number(name) as f32
    }

    pub fn switch(&self, name: &str) -> bool {
        self.raw(name)
            .and_then(|value| value.as_bool())
            .unwrap_or_else(|| {
                matches!(def(name).map(|def| &def.kind), Some(DefKind::Switch(true)))
            })
    }

    pub fn word(&self, name: &str) -> String {
        self.raw(name)
            .and_then(|value| value.as_str().map(str::to_owned))
            .or_else(|| match def(name).map(|def| &def.kind) {
                Some(DefKind::Choice(word)) => Some((*word).to_owned()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// The origin, the center when the word is not known.
    pub fn origin(&self) -> Origin {
        Origin::from_word(&self.word("origin")).unwrap_or(Origin::CENTER)
    }

    /// Does the exit play the entrance backwards?
    pub fn mirrored(&self) -> bool {
        self.switch("exit-mirror")
    }

    /// The span of `component` in `phase`.
    pub fn span(&self, phase: Phase, component: Component) -> Span {
        let stem = component.word();
        let curve = if component.curved() {
            CURVE_ENDS.map(|end| self.amount(&phase.name(&format!("{stem}-curve-{end}"))))
        } else {
            Span::LINEAR
        };
        Span {
            on: self.switch(&phase.name(stem)),
            start: self.amount(&phase.name(&format!("{stem}-start"))),
            end: self.amount(&phase.name(&format!("{stem}-end"))),
            curve,
        }
    }

    /// The curve of the funnel's sides in `phase`.
    pub fn sides(&self, phase: Phase) -> [f32; 4] {
        CURVE_ENDS.map(|end| self.amount(&phase.name(&format!("funnel-sides-{end}"))))
    }

    /// The act `phase` as it is written (for the exit, its own components, mirrored or not).
    pub fn act(&self, phase: Phase) -> Act {
        let n = |stem: &str| self.amount(&phase.name(stem));
        let mut act = Act {
            zoom_from: n("zoom-from"),
            slide_distance: n("slide-distance"),
            bounce_overshoot: n("bounce-overshoot"),
            deform: Deform {
                neck: n("funnel-neck") / 100.,
                travel: n("funnel-travel") / 100.,
                curve: self.sides(phase),
                bend_end: n("funnel-bend-end"),
                slide_start: n("funnel-slide-start"),
                rotation: n("rotation-angle"),
                turns: n("rotation-turns"),
                tilt_x: n("tilt-x"),
                tilt_y: n("tilt-y"),
                perspective: n("tilt-perspective"),
                wave_amplitude: n("waves-amplitude"),
                wave_count: n("waves-count"),
                wave_speed: n("waves-speed"),
                fold_count: n("folds-count"),
                fold_depth: n("folds-depth"),
            },
            ..Act::STILL
        };
        for component in Component::ALL {
            *component.span_mut(&mut act) = self.span(phase, component);
        }
        act
    }

    /// The whole motion.
    pub fn score(&self) -> Score {
        Score {
            origin: self.origin(),
            enter_ms: self.amount("enter-duration"),
            exit_ms: self.amount("exit-duration"),
            enter: self.act(Phase::Entrance),
            exit: (!self.mirrored()).then(|| self.act(Phase::Exit)),
        }
    }
}

/// The number `value` holds for `spec` (`12px` of a length reads as `12`).
fn numeric(spec: Option<&ParamSpec>, value: &Value) -> Option<f64> {
    match spec {
        Some(spec) => spec.numeric_value(value),
        None => match value {
            Value::Number(number) => number.as_f64(),
            Value::String(text) => {
                loof_settings_model::effects::parse_px(text).or_else(|| text.trim().parse().ok())
            }
            _ => None,
        },
    }
}

/// The score `assignment` writes for `effect` at the level `surface`.
pub fn score_of(effect: &EffectInfo, assignment: &Assignment, surface: Option<&str>) -> Score {
    Values::new(effect, assignment, surface).score()
}

// ---------------------------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------------------------

/// Two values that are the same setting of `spec` (`72` and `72.0`, `32px` and `32`).
fn same(spec: &ParamSpec, a: &Value, b: &Value) -> bool {
    match (spec.numeric_value(a), spec.numeric_value(b)) {
        (Some(a), Some(b)) => (a - b).abs() < 1e-6,
        _ => a == b,
    }
}

/// Writes `value` for `name`: at the level of the Effect, its default is not written but removed
/// (the Effect keeps only what differs).
pub(crate) fn put(
    draft: &mut impl ParamWrites,
    effect: &EffectInfo,
    surface: Option<&str>,
    name: &str,
    value: Value,
) {
    let Some(spec) = effect.param(name) else {
        return;
    };
    if surface.is_none() && same(spec, &spec.default, &value) {
        draft.clear_parameter(&effect.id, None, name);
    } else {
        draft.set_parameter(&effect.id, surface, name, value);
    }
}

/// Writes the number `number` for `name`, held on its step and in its bounds.
pub(crate) fn put_number(
    draft: &mut impl ParamWrites,
    effect: &EffectInfo,
    surface: Option<&str>,
    name: &str,
    number: f64,
) {
    if let Some(spec) = effect.param(name) {
        let value = spec.write_number(number);
        put(draft, effect, surface, name, value);
    }
}

/// Writes the span of `component` in `phase`: its switch, its range and its curve.
pub(crate) fn put_span(
    draft: &mut impl ParamWrites,
    effect: &EffectInfo,
    surface: Option<&str>,
    phase: Phase,
    component: Component,
    span: Span,
) {
    let stem = component.word();
    put(
        draft,
        effect,
        surface,
        &phase.name(stem),
        Value::Bool(span.on),
    );
    let (start, end) = span.range();
    put_number(
        draft,
        effect,
        surface,
        &phase.name(&format!("{stem}-start")),
        f64::from(start),
    );
    put_number(
        draft,
        effect,
        surface,
        &phase.name(&format!("{stem}-end")),
        f64::from(end),
    );
    if component.curved() {
        for (end, value) in CURVE_ENDS.iter().zip(span.curve) {
            put_number(
                draft,
                effect,
                surface,
                &phase.name(&format!("{stem}-curve-{end}")),
                f64::from(value),
            );
        }
    }
}

/// `Mirror the entrance` turned off: the exit takes components of its own, `entrance` played
/// backwards (ranges inverted, curves turned), so that what it plays does not change at the switch;
/// its values are the entrance's (`numbers`, by their names without prefix).
pub(crate) fn unmirror_from(
    draft: &mut impl ParamWrites,
    effect: &EffectInfo,
    surface: Option<&str>,
    entrance: &Act,
    numbers: &[(String, f64)],
) {
    let mirrored = entrance.mirrored();
    for component in Component::ALL {
        put_span(
            draft,
            effect,
            surface,
            Phase::Exit,
            component,
            component.span(&mirrored),
        );
    }
    for (name, number) in numbers {
        put_number(draft, effect, surface, &Phase::Exit.name(name), *number);
    }
    put(draft, effect, surface, "exit-mirror", Value::Bool(false));
}

/// [`unmirror_from`] the entrance `values` write.
pub(crate) fn unmirror(
    draft: &mut impl ParamWrites,
    effect: &EffectInfo,
    surface: Option<&str>,
    values: &Values,
) {
    let numbers: Vec<(String, f64)> = Component::ALL
        .iter()
        .flat_map(|component| component.values())
        .map(|name| (name.to_owned(), values.number(name)))
        .collect();
    unmirror_from(
        draft,
        effect,
        surface,
        &values.act(Phase::Entrance),
        &numbers,
    );
}

/// Does the exit have values of its own: a component's switch, range, curve or value written with
/// the `exit-` prefix, at the level `surface` or at the Effect's? `exit-mirror` and `exit-duration`
/// are not the exit's components.
pub(crate) fn exit_has_own(assignment: &Assignment, surface: Option<&str>) -> bool {
    let own = |name: &String| {
        name.starts_with(Phase::Exit.prefix()) && name != "exit-mirror" && name != "exit-duration"
    };
    assignment.parameters.keys().any(own)
        || surface.is_some_and(|surface| {
            assignment
                .overrides
                .get(surface)
                .is_some_and(|level| level.parameters.keys().any(own))
        })
}

/// `Mirror the entrance` switched to `on`. It is only a switch: turned on, the exit keeps every value
/// of its own; turned off, it plays them again. Only an exit that has none yet takes the entrance
/// backwards as its own ([`unmirror`]), so that what it plays does not change at the switch.
pub(crate) fn set_mirror(
    draft: &mut impl ParamWrites,
    effect: &EffectInfo,
    surface: Option<&str>,
    values: &Values,
    on: bool,
) {
    if !on && !exit_has_own(values.assignment, surface) {
        unmirror(draft, effect, surface, values);
    } else {
        put(draft, effect, surface, "exit-mirror", Value::Bool(on));
    }
}

/// The parameters of the manifest as the demonstrations of Settings declare them (captures without a
/// core): the same names, kinds, defaults and bounds.
pub fn demo_parameters() -> Value {
    let mut parameters = serde_json::Map::new();
    for def in manifest() {
        let mut entry = serde_json::Map::new();
        match &def.kind {
            DefKind::Switch(on) => {
                entry.insert("kind".into(), "boolean".into());
                entry.insert("default".into(), Value::Bool(*on));
            }
            DefKind::Number(value) => {
                entry.insert("kind".into(), "number".into());
                entry.insert("default".into(), serde_json::json!(value));
            }
            DefKind::Length(value) => {
                entry.insert("kind".into(), "length".into());
                entry.insert(
                    "default".into(),
                    Value::String(format!(
                        "{}px",
                        loof_settings_model::effects::format_number(*value)
                    )),
                );
            }
            DefKind::Choice(word) => {
                entry.insert("kind".into(), "choice".into());
                entry.insert("default".into(), Value::String((*word).to_owned()));
                entry.insert("values".into(), serde_json::json!(ORIGINS));
            }
        }
        if let Some((min, max, step)) = def.bounds {
            entry.insert("min".into(), serde_json::json!(min));
            entry.insert("max".into(), serde_json::json!(max));
            entry.insert("step".into(), serde_json::json!(step));
        }
        parameters.insert(def.name.clone(), Value::Object(entry));
    }
    Value::Object(parameters)
}

/// The scenarios of the captures (`carve-effect-motion-…`): the Funnel of the Magic lamp chosen,
/// the exit of the Spiral set apart (with the window of the row `Mirror the entrance` pinned), the
/// exit mirroring the entrance, the Slide chosen with the window of its distance pinned, the modal of
/// the origin open.
pub(crate) fn demo(
    shell: &mut crate::app::Shell,
    name: &str,
    cx: &mut gpui::Context<crate::app::Shell>,
) {
    shell.carve.options.motion = Ui::default();
    let catalog = shell.settings.effects_catalog();
    let Some(effect) = catalog.effect(EFFECT).cloned() else {
        return;
    };
    let preset = |id: &str| presets::PRESETS.iter().find(|preset| preset.id == id);
    match name {
        "carve-effect-motion-funnel" => {
            if let Some(preset) = preset("magic-lamp") {
                shell.edit_effects(cx, |draft| {
                    presets::apply(draft, &effect, None, preset, Phase::Entrance);
                });
            }
            let ui = &mut shell.carve.options.motion;
            ui.selected = Component::Funnel;
            ui.frozen = Some(0.55);
        }
        "carve-effect-motion-exit" | "carve-effect-motion-window" => {
            if let Some(preset) = preset("spiral") {
                shell.edit_effects(cx, |draft| {
                    presets::apply(draft, &effect, None, preset, Phase::Entrance);
                });
            }
            let assignment = shell.settings.effect_assignment(&effect);
            let values = Values::new(&effect, &assignment, None);
            shell.edit_effects(cx, |draft| unmirror(draft, &effect, None, &values));
            let ui = &mut shell.carve.options.motion;
            ui.phase = Phase::Exit;
            ui.selected = Component::Rotation;
            ui.frozen = Some(0.4);
            if name == "carve-effect-motion-window" {
                follow_row("exit-mirror", cx);
            }
        }
        "carve-effect-motion-slide" => {
            // The Slide on, chosen, the window of its `Distance` pinned: a row with a slider in the
            // pane beside the list, with the window docked.
            shell.edit_effects(cx, |draft| {
                put(draft, &effect, None, "slide", Value::Bool(true));
            });
            let ui = &mut shell.carve.options.motion;
            ui.selected = Component::Slide;
            ui.frozen = Some(0.4);
            follow_row("slide-distance", cx);
        }
        "carve-effect-motion-mirror" => {
            shell.carve.options.motion.phase = Phase::Exit;
            shell.carve.options.motion.frozen = Some(0.4);
        }
        "carve-effect-motion-origin" => shell.carve.options.motion.origin_open = true,
        _ => {}
    }
}

/// Pins the window of the row of the parameter `name`, after the page has settled (as
/// `carve-effect-window`).
fn follow_row(name: &'static str, cx: &mut gpui::Context<crate::app::Shell>) {
    cx.spawn(async move |shell, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(1_500))
            .await;
        shell
            .update(cx, |shell, cx| {
                // The row is the Theme's when the Theme carries the Effect.
                let id = match shell.settings.theme_effect_node(EFFECT) {
                    Some(node) => crate::carve::row_window::real::look_row_id(
                        &loof_settings_model::theme_effects::theme_key(&node, name),
                    ),
                    None => format!("rw-effect-{EFFECT}-{name}-common").into(),
                };
                shell.row_window_follow(id);
                cx.notify();
            })
            .ok();
    })
    .detach();
}

#[cfg(test)]
mod tests;
