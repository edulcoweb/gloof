//! The card of the Wind of the Effect Weather (once the Effect Windy): a gust of the wind its
//! three settings make, over a small Dock. The page itself is [`super::weather`]'s.
//!
//! The wind is the shell's own: [`loof_style::wind::Wind`] runs here with the same field, the same
//! seed and the same springs as on a Dock, so the card plays a gust the Dock will see. It starts a
//! second before the strongest gust of the first two minutes of that wind that blows across the
//! Dock (a gentle wind shows a gentle gust, a stormy one a gale), and lasts as long as it does, so
//! that its turn is seen: the streaks above the Dock run the way it blows and turn with it, and fade
//! with its strength; the two icons lean the way the wind across them blows, each a damped spring of
//! its own that lags the gust, swings a little past it and sways back. Only the drawing is small: the
//! icons stand where a Dock's would on the screen, so the gust reaches each one as late as there.
//!
//! The card replays when a setting changes, as the cards of Liquid do; under reduced motion it
//! stays calm, as the shell does.

use std::hash::{Hash, Hasher};

use super::mini_dock::neutral_icon;
use gpui::{AnyElement, App, PathBuilder, Window, canvas, div, point, prelude::*, px};
use loof_gpui_kit::playback::Playhead;
use loof_gpui_kit::preview_cards::{PREVIEW_HEIGHT, PreviewCards, PreviewChoice};
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, mix_hsla, tokens};
use loof_gpui_kit::transformed::Tilted;
use loof_settings_model::effects::{Assignment, EffectInfo};
use loof_style::wind::{CENTER, Point, SEED, Sway, Wind};

/// The Wind's settings (manifest names of the Effect Weather).
const INTENSITY: &str = "wind_intensity";
const FREQUENCY: &str = "wind_frequency";
const VARIABILITY: &str = "wind_variability";

/// The icons, where a Dock's stand on the screen: about the screen's middle, a Dock's stride
/// apart, in its physical pixels.
const STRIDE: f32 = 52.;
const COUNT: usize = 2;
/// What the card draws: the side of an icon, the room between two, and where their base rests.
const DRAWN: f32 = 20.;
const DRAWN_STRIDE: f32 = 26.;
const BASE: f32 = 42.;
/// The Dock under them: its top, height and side margin in the card, px.
const DOCK_TOP: f32 = 18.;
const DOCK_HEIGHT: f32 = 28.;
const DOCK_MARGIN: f32 = 3.;
/// The lean is drawn this much larger than on the Dock, so that a card this small shows it.
const LEAN_GAIN: f32 = 2.2;
/// The longest the card plays, from a second before the gust, ms.
pub const DEMO_MS: u32 = 7_000;
const LEAD: f64 = 1.;
/// The gust the card plays is chosen among the first this many seconds of the wind (after the
/// first few, which every wind starts with a calm in).
const LOOK_FROM: f64 = 5.;
const LOOK_TO: f64 = 120.;
/// The least share of a gust's direction across the Dock for the card to play it: it must lean
/// the icons.
const ACROSS: f32 = 0.6;
/// The streaks that show where the wind blows and how hard: how many, their length at rest and in
/// a gale, how fast they run (px/s on the card), and the stretch of the card they run over.
const STREAKS: usize = 6;
const STREAK: f32 = 7.;
const STREAK_GALE: f32 = 16.;
const STREAK_SPEED: f32 = 34.;
const STREAK_REACH: f32 = 44.;
/// The middle of the streaks in the card, px.
const STREAK_MIDDLE: (f32, f32) = (32., 24.);

/// What the card plays: the wind of the settings and when its gust comes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preview {
    wind: Wind,
    /// Seconds on the clock of the wind at the start of the card.
    start: f64,
}

/// What the card draws at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    /// The lean of each icon, degrees, clockwise.
    leans: [f32; COUNT],
    /// Where the wind blows toward over the Dock, and how strongly the streaks show it (0..1).
    dir: [f32; 2],
    strength: f32,
    /// How far the streaks have run down the wind, px of the card.
    run: f32,
}

impl Frame {
    const CALM: Self = Self {
        leans: [0.; COUNT],
        dir: [1., 0.],
        strength: 0.,
        run: 0.,
    };
}

/// Where the icon `at` of the card stands on the screen.
fn place(at: usize) -> Point {
    let offset = (at as f32 - (COUNT - 1) as f32 / 2.) * STRIDE;
    [CENTER[0] + offset, CENTER[1]]
}

impl Preview {
    /// The preview of the settings of `effect` on `surface` (the Effect's own level for `None`).
    pub fn of(effect: &EffectInfo, assignment: &Assignment, surface: Option<&str>) -> Self {
        let percent = |name: &str| {
            effect
                .param(name)
                .and_then(|spec| spec.numeric_value(&assignment.value_of(surface, spec)))
                .map_or(0.5, |value| (value / 100.) as f32)
        };
        Self::new(Wind {
            intensity: percent(INTENSITY),
            frequency: percent(FREQUENCY),
            variability: percent(VARIABILITY),
        })
    }

    fn new(wind: Wind) -> Self {
        // The strongest gust of the first two minutes that blows across the Dock: the first of
        // those that come close to it.
        let across = || {
            wind.gusts(SEED, LOOK_FROM, LOOK_TO)
                .filter(|gust| gust.angle.cos().abs() >= ACROSS)
        };
        let strongest = across().map(|gust| gust.peak).fold(0., f32::max);
        let start = across()
            .find(|gust| gust.peak >= 0.85 * strongest)
            .map_or(LOOK_FROM, |gust| gust.start - LEAD);
        Self { wind, start }
    }

    /// A value that changes when what the card draws changes.
    pub fn token(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        format!("{:?}", self.wind).hash(&mut hasher);
        hasher.finish()
    }

    /// What the card draws `ms` into it (`None`: at rest, the calm before the gust).
    fn at(&self, ms: Option<f32>) -> Frame {
        let Some(ms) = ms else {
            return Frame::CALM;
        };
        let t = self.start + f64::from(ms) / 1_000.;
        let leans = std::array::from_fn(|at| {
            self.wind
                .lean_deg(t, place(at), [1., 0.], Sway::of(at as u32))
                * LEAN_GAIN
        });
        let air = self.wind.air(t, CENTER);
        // The breeze shows faint streaks; a gust brings them out, as strong as it blows.
        let strength = self.wind.drive() * (0.15 + 0.85 * ((air.level - 0.2) / 0.6).clamp(0., 1.));
        Frame {
            leans,
            dir: air.dir,
            strength,
            run: STREAK_SPEED * (0.4 + 1.6 * air.level) * ms / 1_000.,
        }
    }

    /// The card: one, named after what it plays, which the page replays when a setting changes.
    pub fn cards(&self, id: gpui::ElementId, reduced: bool) -> PreviewCards {
        let preview = *self;
        let mut cards = PreviewCards::new(
            id,
            move |_index, head, _window: &mut Window, cx: &mut App| {
                let t = tokens(cx);
                let ms = match head {
                    Playhead::Playing(elapsed) => Some(elapsed.as_secs_f32() * 1_000.),
                    _ => None,
                };
                draw(preview.at(ms), &t)
            },
        )
        .selected(GUST)
        .reduced(reduced)
        .preview_height(PREVIEW_HEIGHT)
        .replay(self.token())
        .choice(PreviewChoice::new(GUST, "Gust").demo(DEMO_MS));
        if let Some(elapsed) = super::demo::frozen_card(super::weather::EFFECT, PREVIEW) {
            cards = cards.frozen(0, elapsed);
        }
        cards
    }
}

/// The value of the one card, and the name a capture freezes it under (`wind=gust@2600`).
const GUST: &str = "gust";
const PREVIEW: &str = "wind";

/// Where the streak `line` stands in the frame of the wind: how far down it, wrapped within the
/// reach of the streaks, and how far across.
fn streak(line: usize, run: f32) -> (f32, f32) {
    let spread = line as f32 / STREAKS as f32;
    let along = (spread * 1.7 * STREAK_REACH + run).rem_euclid(STREAK_REACH) - STREAK_REACH / 2.;
    let across = (spread - 0.5 + 0.5 / STREAKS as f32) * 34. + 3. * (line as f32 * 2.3).sin();
    (along, across)
}

/// The Dock and its two icons, leaning, under the streaks of the wind.
fn draw(frame: Frame, t: &Tokens) -> AnyElement {
    let ink = t.colors.text_muted;
    let streaks = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            if frame.strength <= 0.01 {
                return;
            }
            let [dx, dy] = frame.dir;
            let (sx, sy) = (-dy, dx);
            let length = STREAK + (STREAK_GALE - STREAK) * frame.strength;
            for line in 0..STREAKS {
                let (along, across) = streak(line, frame.run);
                // Faint where a streak comes in and where it leaves.
                let edge = 1. - (2. * along / STREAK_REACH).abs().powi(4);
                let (x, y) = (
                    STREAK_MIDDLE.0 + along * dx + across * sx,
                    STREAK_MIDDLE.1 + along * dy + across * sy,
                );
                let at = |k: f32| {
                    point(
                        bounds.origin.x + px(x + k * dx * length / 2.),
                        bounds.origin.y + px(y + k * dy * length / 2.),
                    )
                };
                let mut path = PathBuilder::stroke(px(1.5));
                path.move_to(at(-1.));
                path.line_to(at(1.));
                if let Ok(path) = path.build() {
                    window.paint_path(path, alpha_hsla(ink, 0.8 * frame.strength * edge));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let dock = div()
        .absolute()
        .left(px(DOCK_MARGIN))
        .top(px(DOCK_TOP))
        .w(px(64. - 2. * DOCK_MARGIN))
        .h(px(DOCK_HEIGHT))
        .rounded(px(9.))
        .bg(mix_hsla(t.colors.text_muted, 14., t.colors.raised))
        .border_1()
        .border_color(alpha_hsla(t.colors.text_muted, 0.3));
    let mut scene = div().size_full().relative().child(dock);
    let first = 32. - DRAWN_STRIDE * (COUNT - 1) as f32 / 2. - DRAWN / 2.;
    for (at, lean) in frame.leans.iter().enumerate() {
        // Turned about the middle of its base: the icon sits in the top half of a box twice its
        // height, which turns about its middle.
        let icon = div()
            .w(px(DRAWN))
            .h(px(2. * DRAWN))
            .child(neutral_icon(DRAWN, t));
        scene = scene.child(
            div()
                .absolute()
                .left(px(first + at as f32 * DRAWN_STRIDE))
                .top(px(BASE - DRAWN))
                .child(Tilted::new(icon, 1., *lean)),
        );
    }
    scene.child(streaks).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wind(intensity: f32, variability: f32) -> Wind {
        Wind {
            intensity,
            frequency: 0.5,
            variability,
        }
    }

    fn frames(preview: &Preview) -> Vec<Frame> {
        (0..DEMO_MS / 50)
            .map(|step| preview.at(Some(step as f32 * 50.)))
            .collect()
    }

    fn peak_lean(preview: &Preview) -> f32 {
        frames(preview)
            .iter()
            .map(|frame| frame.leans[0].abs())
            .fold(0., f32::max)
    }

    #[test]
    fn the_card_plays_a_gust_and_rests_calm() {
        let preview = Preview::new(wind(0.5, 0.5));
        assert!(peak_lean(&preview) > 2., "{}", peak_lean(&preview));
        assert_eq!(preview.at(None), Frame::CALM);
        assert!(
            frames(&preview).iter().any(|frame| frame.strength > 0.3),
            "no streak shows the gust"
        );
    }

    #[test]
    fn more_intensity_leans_the_icons_further() {
        let soft = peak_lean(&Preview::new(wind(0.2, 0.5)));
        let hard = peak_lean(&Preview::new(wind(1., 0.5)));
        assert!(hard > soft * 2., "{hard} !> 2 × {soft}");
    }

    #[test]
    fn the_icons_do_not_lean_as_one() {
        let preview = Preview::new(wind(0.8, 0.8));
        let apart = frames(&preview)
            .iter()
            .any(|frame| (frame.leans[0] - frame.leans[COUNT - 1]).abs() > 0.3);
        assert!(apart, "every icon leans the same");
    }

    /// A gale of full Variability turns as the card plays: its streaks turn with it.
    #[test]
    fn the_wind_turns_on_the_card() {
        let preview = Preview::new(wind(0.9, 1.));
        let strong: Vec<[f32; 2]> = frames(&preview)
            .iter()
            .filter(|frame| frame.strength > 0.5)
            .map(|frame| frame.dir)
            .collect();
        assert!(strong.len() > 10, "{}", strong.len());
        let widest = strong
            .iter()
            .flat_map(|a| strong.iter().map(move |b| a[0] * b[0] + a[1] * b[1]))
            .fold(1f32, f32::min);
        assert!(widest < 0.94, "the wind kept its direction: {widest}");
    }

    #[test]
    fn a_setting_changes_the_token() {
        assert_ne!(
            Preview::new(wind(0.5, 0.5)).token(),
            Preview::new(wind(0.6, 0.5)).token()
        );
    }
}
