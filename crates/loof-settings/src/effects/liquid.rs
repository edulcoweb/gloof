//! The previews of the Liquid Effect: the cards of its `character`, each a small row
//! of Dock icons floating on the liquid it names, and the same three liquids opening and closing a
//! small Presentation.
//!
//! The water is the Dock's own: [`loof_style::liquid::Liquid`] runs here with the same physics, the
//! same share of the motion and the same bounds as in the Dock, on a row of the Dock's real size
//! (icons of 40 px, a stride of 52 px). Only the drawing is small: what the water gives an icon
//! (its lift and its tilt) is read in the Dock's pixels, then scaled down to the card. The card of
//! the chosen character plays what the settings hold (the amount and the physics, edited or not),
//! the others their own preset at that amount, so that the three can be told apart at a glance.
//!
//! The scene is the one that tells liquids apart: a fourth icon drops into the row and splashes,
//! then the pointer sweeps along it. It is computed once, frame by frame at 60 Hz, when the cards
//! are built, and the card only reads the frame its playhead stands at.
//!
//! On the popups the liquid does not move the popup, it is its material: the same card, once its row
//! of icons has settled, opens a miniature popup with the animation of Popup motion, and the
//! outline of the popup ripples as the liquid body of the host does
//! ([`loof_style::popup_body::PopupBody`], run by [`super::liquid_popup`]), then calms. The chosen
//! card plays the physics of the page. One grid of cards, so: the preset is one choice for the Docks
//! and the popups.

use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use super::liquid_popup::PopupScene;
use super::mini_dock::neutral_icon;
use gpui::{AnyElement, App, Window, div, prelude::*, px};
use loof_gpui_kit::playback::Playhead;
use loof_gpui_kit::preview_cards::{PREVIEW_HEIGHT, PreviewCards, PreviewChoice};
use loof_gpui_kit::tokens::{alpha_hsla, tokens};
use loof_gpui_kit::transformed::Tilted;
use loof_settings_model::effects::{Assignment, EffectInfo, ParamSpec, preset_applies};
use loof_style::DockLiquid;
use loof_style::body::BodyParams;
use loof_style::fluid::SurfaceParams;
use loof_style::liquid::{Frame, HIGHLIGHTS_DEFAULT, Liquid, Reading, WAKE_DEFAULT};
use loof_style::popup_body::{IMPACT_DEFAULT, PopupLiquid};

/// The scenes of the cards, one per choice (`None`: a choice with no liquid).
type Scenes = Vec<Option<(Scene, PopupScene)>>;

thread_local! {
    /// The scenes of the last cards built, and what they were built for.
    static SCENES: std::cell::RefCell<Option<(u64, Scenes)>> =
        const { std::cell::RefCell::new(None) };
}

/// The bundled Effect these previews belong to.
pub const EFFECT: &str = "gloof-liquid";

/// Its settings the cards read (manifest names).
const CHARACTER: &str = "character";
const AMOUNT: &str = "amount";

/// The settings of the page, in the order it shows them: the preset first, as an accelerator for
/// what follows it (the amount and the four physics settings it fills in).
pub const KNOWN: [&str; 10] = [
    CHARACTER,
    AMOUNT,
    "stiffness",
    "damping",
    "highlights",
    "impact",
    "wake_strength",
    "wake_width",
    "wave_speed",
    "viscosity",
];

/// The groups of the page (the settings of an Effect would otherwise come in alphabetical order):
/// the preset alone, then the physics a Dock and a popup share, then the Docks (what the Effect
/// applies to leads them, then the settings of the surface of a Dock alone). The Bars follow, with
/// only what the Effect applies to, and the popups come last (`carve::options::effect`).
pub fn blocks() -> Vec<super::Block> {
    let block = |title, params: &[&'static str], scope| super::Block {
        title,
        help: None,
        params: params.to_vec(),
        dependents: false,
        switched: false,
        scope,
    };
    vec![
        block(None, &[CHARACTER], false),
        block(
            Some("Physics"),
            &[
                AMOUNT,
                "stiffness",
                "damping",
                "highlights",
                "impact",
                "wake_strength",
                "wake_width",
            ],
            false,
        ),
        block(Some("Docks"), &["wave_speed", "viscosity"], true),
    ]
}

/// The row, in the Dock's own pixels: the size of an icon and the distance between two.
const ICON: f32 = 40.;
const STRIDE: f32 = 52.;
/// The icons of the row once the fourth has dropped in.
const COUNT: usize = 4;
/// The step of the simulation, as a 60 Hz screen draws it.
const STEP_MS: f32 = 1_000. / 60.;
/// The fourth icon drops in at this time, in milliseconds, and takes this long to appear.
const DROP_AT_MS: f32 = 250.;
const APPEAR_MS: f32 = 140.;
/// The pointer sweeps along the row between these times, at the speed of a quick gesture (px/s).
const SWEEP_FROM_MS: f32 = 1_700.;
const SWEEP_SPEED: f32 = 520.;
/// The whole scene, in milliseconds: the water has settled after the sweep.
const SCENE_MS: f32 = 4_200.;
/// What the card draws: the width of an icon, in px (the row of four must fit the well of a card).
const DRAWN: f32 = 12.;
/// The vertical motion is drawn this many times larger than the scale of the card says: a lift of
/// a few px in the Dock would not be seen at this size.
const LIFT_GAIN: f32 = 3.5;
/// The free height above the row, in px, for the highest lift, and under it.
const ABOVE: f32 = 26.;
const BELOW: f32 = 22.;

/// What the card of one character plays: the readings of each icon, a frame at a time.
#[derive(Clone)]
struct Scene {
    frames: std::rc::Rc<Vec<[Reading; COUNT]>>,
}

impl Scene {
    /// Runs the water of `kind`, `amount` and `params` through the scene.
    fn run(kind: DockLiquid, amount: f32, params: SurfaceParams) -> Self {
        let mut liquid = Liquid::configured(kind, amount, params);
        let keys = ["a", "b", "c", "d"];
        let centers: Vec<f32> = (0..COUNT).map(|at| (at as f32 + 0.5) * STRIDE).collect();
        let length = COUNT as f32 * STRIDE;
        let base = Instant::now();
        let steps = (SCENE_MS / STEP_MS).ceil() as usize + 1;
        let mut frames = Vec::with_capacity(steps);
        for step in 0..steps {
            let ms = step as f32 * STEP_MS;
            let count = if ms >= DROP_AT_MS { COUNT } else { COUNT - 1 };
            let at = SWEEP_SPEED * (ms - SWEEP_FROM_MS) / 1_000.;
            let pointer = (ms >= SWEEP_FROM_MS && at <= length).then_some(at.max(0.));
            liquid.begin(base + Duration::from_secs_f32(ms / 1_000.));
            liquid.frame(Frame {
                count,
                key: |at| keys[at],
                wave: |_| 1.,
                centers: &centers[..count],
                length,
                stride: STRIDE,
                size: ICON,
                pointer,
                dragged: None,
            });
            liquid.sample(count, |at| Some((centers[at], ICON, 2. * ICON)));
            let mut row = [Reading::default(); COUNT];
            for (at, read) in row.iter_mut().enumerate().take(count) {
                *read = liquid.floating(at);
            }
            frames.push(row);
        }
        Self {
            frames: std::rc::Rc::new(frames),
        }
    }

    fn frame_at(&self, ms: f32) -> [Reading; COUNT] {
        let at = (ms.max(0.) / STEP_MS) as usize;
        self.frames
            .get(at)
            .or_else(|| self.frames.last())
            .copied()
            .unwrap_or_default()
    }

    /// The calm row once everything has settled: what reduced motion shows, and what a card shows
    /// at rest.
    fn end(&self) -> [Reading; COUNT] {
        [Reading::default(); COUNT]
    }
}

/// The previews of the `character` of a Liquid Effect, at one level: the amount and the physics
/// the level resolves to.
#[derive(Clone, Debug, PartialEq)]
pub struct Previews {
    selected: DockLiquid,
    amount: f32,
    /// The stiffness, wave speed, damping and viscosity the settings hold.
    controls: [f32; 4],
    /// The four physics settings were edited: they are no longer the preset of `selected`, so no
    /// card is the one in use (the character still gives the icons their share of the motion).
    custom: bool,
}

impl Previews {
    /// The previews of `spec` if it is the character of the Liquid Effect.
    pub fn of(
        effect: &EffectInfo,
        assignment: &Assignment,
        spec: &ParamSpec,
        surface: Option<&str>,
    ) -> Option<Self> {
        if effect.id != EFFECT || spec.name != CHARACTER {
            return None;
        }
        let selected = assignment
            .value_of(surface, spec)
            .as_str()
            .and_then(character_of)
            .unwrap_or(DockLiquid::Water);
        let number = |name: &str, fallback: f32| {
            effect
                .param(name)
                .and_then(|spec| spec.numeric_value(&assignment.value_of(surface, spec)))
                .map_or(fallback, |value| value as f32)
        };
        let preset = SurfaceParams::of(selected);
        Some(Self {
            selected,
            amount: number(AMOUNT, 1.),
            custom: !preset_applies(effect, assignment, surface, CHARACTER),
            controls: [
                number("stiffness", preset.stiffness),
                number("wave_speed", preset.wave_speed()),
                number("damping", preset.damping),
                number("viscosity", preset.smoothing),
            ],
        })
    }

    /// The physics the card of `kind` plays: the settings for the chosen character, its preset for
    /// the others.
    fn physics(&self, kind: DockLiquid) -> SurfaceParams {
        if kind == self.selected {
            let [stiffness, wave_speed, damping, viscosity] = self.controls;
            SurfaceParams::from_controls(stiffness, wave_speed, damping, viscosity)
        } else {
            SurfaceParams::of(kind)
        }
    }

    /// A value that changes when what the cards draw changes.
    pub fn token(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        format!("{:?} {} {:?}", self.selected, self.amount, self.controls).hash(&mut hasher);
        hasher.finish()
    }

    /// The grid of cards for `spec`: `selected` is the value shown as chosen, `marked` the one that
    /// carries the tag `mark`. A card plays the row of Dock icons on its liquid, then, once the
    /// water has settled, the miniature Presentation opening and closing on the same liquid: one
    /// preset, both motions seen. Each card keeps its name at rest.
    pub fn cards(
        &self,
        id: gpui::ElementId,
        spec: &ParamSpec,
        selected: &str,
        marked: &str,
        mark: &'static str,
        reduced: bool,
    ) -> PreviewCards {
        // A card is shown as chosen only while the physics are its preset's.
        let selected = if self.custom { "" } else { selected };
        // The page draws again at every frame the cards play: the physics run once per setting.
        let key = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            self.token().hash(&mut hasher);
            for choice in &spec.choices {
                choice.value.hash(&mut hasher);
            }
            hasher.finish()
        };
        let scenes: Scenes = SCENES.with_borrow_mut(|cache| {
            if let Some((cached, scenes)) = cache.as_ref()
                && *cached == key
            {
                return scenes.clone();
            }
            let scenes: Scenes = spec
                .choices
                .iter()
                .map(|choice| {
                    character_of(&choice.value).map(|kind| {
                        (
                            Scene::run(kind, self.amount, self.physics(kind)),
                            PopupScene::run(&self.popup_liquid(kind)),
                        )
                    })
                })
                .collect();
            *cache = Some((key, scenes.clone()));
            scenes
        });
        let content = scenes.clone();
        let mut cards = PreviewCards::new(
            id,
            move |index, head, _window: &mut Window, cx: &mut App| {
                let t = tokens(cx);
                let card = content.get(index).and_then(Option::as_ref);
                let ms = match head {
                    Playhead::Playing(elapsed) => Some(elapsed.as_secs_f32() * 1_000.),
                    _ => None,
                };
                match (card, ms) {
                    // The popup after the row: the same liquid, on a Presentation.
                    (Some((_, popup)), Some(ms)) if ms >= SCENE_MS && popup.demo_ms() > 0. => popup
                        .draw(
                            Playhead::Playing(Duration::from_secs_f32((ms - SCENE_MS) / 1_000.)),
                            &t,
                        ),
                    (Some((scene, _)), Some(ms)) => draw(&scene.frame_at(ms), appearing(ms), &t),
                    (Some((scene, _)), None) => draw(&scene.end(), 1., &t),
                    (None, _) => draw(&[Reading::default(); COUNT], 1., &t),
                }
            },
        )
        .selected(selected.to_owned())
        .reduced(reduced)
        .preview_height(PREVIEW_HEIGHT)
        .replay(self.token());
        for (choice, card) in spec.choices.iter().zip(&scenes) {
            let mut item = PreviewChoice::new(choice.value.clone(), choice.label.clone());
            if choice.value == marked {
                item = item.note(mark);
            }
            if let Some((_, popup)) = card {
                item = item.demo((SCENE_MS + popup.demo_ms()).round() as u32);
            }
            cards = cards.choice(item);
        }
        cards
    }

    /// The liquid the popup of the card of `kind` is made of: the physics of the page for the chosen
    /// character, its preset for the others.
    fn popup_liquid(&self, kind: DockLiquid) -> PopupLiquid {
        if kind == self.selected {
            let [stiffness, wave_speed, damping, viscosity] = self.controls;
            PopupLiquid {
                character: kind,
                amount: self.amount,
                params: BodyParams::from_controls(stiffness, wave_speed, damping, viscosity),
                highlights: HIGHLIGHTS_DEFAULT,
                impact: IMPACT_DEFAULT,
                wake_strength: WAKE_DEFAULT,
                wake_width: WAKE_DEFAULT,
            }
        } else {
            PopupLiquid::preset(kind, self.amount)
        }
    }
}

fn character_of(word: &str) -> Option<DockLiquid> {
    match word {
        "water" => Some(DockLiquid::Water),
        "honey" => Some(DockLiquid::Honey),
        "mercury" => Some(DockLiquid::Mercury),
        _ => None,
    }
}

/// How much of the fourth icon shows at `ms`: it is not there before it drops in, then fades in.
fn appearing(ms: f32) -> f32 {
    ((ms - DROP_AT_MS) / APPEAR_MS).clamp(0., 1.)
}

/// The row at `row`, the fourth icon shown `present` (0 to 1).
fn draw(row: &[Reading; COUNT], present: f32, t: &loof_gpui_kit::tokens::Tokens) -> AnyElement {
    let k = DRAWN / ICON;
    let stride = STRIDE * k;
    let width = stride * (COUNT as f32 - 1.) + DRAWN;
    let mut strip = div()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(ABOVE + DRAWN));
    for (at, read) in row.iter().enumerate() {
        let shown = if at == COUNT - 1 { present } else { 1. };
        if shown <= 0. {
            continue;
        }
        // Positive lift rises from the edge; a positive tilt turns counter-clockwise on screen.
        let lift = read.lift * k * LIFT_GAIN;
        let icon = Tilted::new(neutral_icon(DRAWN, t), 1., -read.tilt_deg);
        strip = strip.child(
            div()
                .absolute()
                .left(px(at as f32 * stride))
                .bottom(px(lift.clamp(-4., ABOVE - 2.)))
                .opacity(shown)
                .child(icon),
        );
    }
    // The edge the icons rest on: without it a lift has nothing to be read against.
    let edge = div()
        .w(px(width + 8.))
        .h(px(1.))
        .mt(px(1.))
        .bg(alpha_hsla(t.colors.text_muted, 0.35));
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_end()
        .pb(px(BELOW - 2.))
        .child(strip)
        .child(edge)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(scene: &Scene) -> f32 {
        scene
            .frames
            .iter()
            .flat_map(|row| row.iter())
            .map(|read| read.lift.abs())
            .fold(0., f32::max)
    }

    #[test]
    fn each_character_moves_the_icons_and_comes_to_rest() {
        for kind in [DockLiquid::Water, DockLiquid::Honey, DockLiquid::Mercury] {
            let scene = Scene::run(kind, 1., SurfaceParams::of(kind));
            assert!(peak(&scene) > 0.3, "{kind:?} does not move");
            let last = scene.frame_at(SCENE_MS);
            assert!(
                last.iter().all(|read| read.lift.abs() < 0.5),
                "{kind:?} has not settled: {last:?}"
            );
        }
    }

    #[test]
    fn a_louder_amount_lifts_the_icons_higher() {
        let water = SurfaceParams::of(DockLiquid::Water);
        let quiet = peak(&Scene::run(DockLiquid::Water, 0.5, water));
        let loud = peak(&Scene::run(DockLiquid::Water, 3., water));
        assert!(loud > quiet, "{loud} !> {quiet}");
    }

    #[test]
    fn the_scene_is_calm_before_anything_drops_and_without_amount() {
        let water = SurfaceParams::of(DockLiquid::Water);
        let scene = Scene::run(DockLiquid::Water, 1., water);
        assert!(
            scene
                .frame_at(0.)
                .iter()
                .all(|read| read.lift == 0. && read.tilt_deg == 0.)
        );
        let flat = Scene::run(DockLiquid::Water, 0., water);
        assert!(peak(&flat) < 1e-3, "an amount of zero moves the icons");
    }

    #[test]
    fn the_chosen_card_plays_the_settings_and_the_others_their_preset() {
        let previews = Previews {
            selected: DockLiquid::Honey,
            amount: 1.,
            controls: [900., 600., 10., 100.],
            custom: true,
        };
        assert_eq!(
            previews.physics(DockLiquid::Water),
            SurfaceParams::of(DockLiquid::Water)
        );
        let own = previews.physics(DockLiquid::Honey);
        assert_ne!(own, SurfaceParams::of(DockLiquid::Honey));
        assert!((own.stiffness - 900.).abs() < 1e-3);
    }

    #[test]
    fn the_token_follows_what_the_cards_draw() {
        let a = Previews {
            selected: DockLiquid::Water,
            amount: 1.,
            controls: [280., 380., 7., 300.],
            custom: false,
        };
        let mut b = a.clone();
        assert_eq!(a.token(), b.token());
        b.amount = 2.;
        assert_ne!(a.token(), b.token());
    }

    #[test]
    fn a_card_is_chosen_only_while_the_physics_are_its_preset() {
        let manifest = || {
            serde_json::json!({
                "available": true, "revision": "sha256:effects",
                "effects": [{
                    "id": EFFECT, "name": "Liquid", "version": "1.0.0",
                    "targets": ["dock", "surfaces"],
                    "zones": ["dock.icon.float", "surfaces.motion.enter", "surfaces.motion.exit"],
                    "parameters": {
                        "character": { "kind": "choice", "default": "water",
                            "values": ["water", "honey", "mercury"] },
                        "amount": { "kind": "number", "default": 1.0, "min": 0.0, "max": 8.0 },
                        "stiffness": { "kind": "number", "default": 280.0 },
                        "wave_speed": { "kind": "number", "default": 380.0 },
                        "damping": { "kind": "number", "default": 7.0 },
                        "viscosity": { "kind": "number", "default": 300.0 }
                    }
                }],
                "assignments": [], "surfaces": [{ "id": "dock", "kind": "dock" }]
            })
        };
        let of = |physics: [f64; 4]| {
            let mut draft = loof_settings_model::drafts::EffectsDraft::adopt(&manifest());
            draft.set_effect_enabled(EFFECT, true);
            draft.set_parameter(EFFECT, None, "character", serde_json::json!("honey"));
            for (name, value) in ["stiffness", "wave_speed", "damping", "viscosity"]
                .iter()
                .zip(physics)
            {
                draft.set_parameter(EFFECT, None, name, serde_json::json!(value));
            }
            let catalog = draft.catalog(None);
            let effect = catalog.effect(EFFECT).unwrap().clone();
            let assignment = draft.assignment(EFFECT).unwrap();
            let spec = effect.param(CHARACTER).unwrap().clone();
            Previews::of(&effect, &assignment, &spec, None).unwrap()
        };
        assert!(!of([120., 200., 30., 1500.]).custom, "honey's own physics");
        assert!(of([500., 200., 30., 1500.]).custom, "an edited stiffness");
    }

    #[test]
    fn the_fourth_icon_appears_after_it_drops() {
        assert_eq!(appearing(0.), 0.);
        assert_eq!(appearing(DROP_AT_MS + APPEAR_MS), 1.);
        assert!(appearing(DROP_AT_MS + APPEAR_MS / 2.) > 0.4);
    }
    fn previews(selected: DockLiquid, amount: f32, controls: [f32; 4]) -> Previews {
        Previews {
            selected,
            amount,
            controls,
            custom: false,
        }
    }

    #[test]
    fn the_page_is_the_preset_then_physics_then_docks_and_the_popups_come_last() {
        let blocks = blocks();
        assert_eq!(blocks[0].params, [CHARACTER]);
        assert_eq!(blocks[0].title, None);
        assert_eq!(blocks[1].title, Some("Physics"));
        assert_eq!(
            blocks[1].params,
            [
                AMOUNT,
                "stiffness",
                "damping",
                "highlights",
                "impact",
                "wake_strength",
                "wake_width"
            ]
        );
        // What the Effect applies to leads the Docks, whose own settings follow; the title does not
        // say "only" nor repeat itself.
        assert_eq!(blocks[2].title, Some("Docks"));
        assert!(blocks[2].scope && blocks.iter().filter(|block| block.scope).count() == 1);
        assert_eq!(blocks[2].params, ["wave_speed", "viscosity"]);
        let named: Vec<&str> = blocks
            .iter()
            .flat_map(|block| block.params.clone())
            .collect();
        assert_eq!(named, KNOWN, "every setting has its place, once");
    }

    #[test]
    fn on_a_popup_the_chosen_card_plays_the_physics_of_the_page() {
        let edited = previews(DockLiquid::Honey, 1., [900., 600., 10., 100.]);
        assert_eq!(
            edited.popup_liquid(DockLiquid::Water),
            PopupLiquid::preset(DockLiquid::Water, 1.)
        );
        assert_ne!(
            edited.popup_liquid(DockLiquid::Honey),
            PopupLiquid::preset(DockLiquid::Honey, 1.)
        );
        assert!((edited.popup_liquid(DockLiquid::Honey).params.stiffness - 900.).abs() < 1e-3);
        // The one grid replays on any of them.
        let mut other = edited.clone();
        other.controls[3] = 900.;
        assert_ne!(edited.token(), other.token());
    }
}
