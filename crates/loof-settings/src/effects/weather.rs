//! The page of the Effect Weather: its Wind, its Rain and its Lightning, each a switch with
//! its settings under it, and the cards that play the parts that are on over a small Dock.
//!
//! The Wind's card is [`super::windy`]'s. The Rain's card lays drops on the Dock: each forms, grows,
//! then slides down and fades, leaving a fainter trail, with the size, number and pace of the
//! settings. The Lightning's card waits a moment, then lights the Dock twice and lets the afterglow
//! die, with a filament across it; the light is as strong as Flash says
//! (`loof_style::weather::flash_envelope`, the shader's own envelope). They replay when a setting
//! changes and stay still under reduced motion, as the shell does.

use std::hash::{Hash, Hasher};

use gpui::{AnyElement, App, PathBuilder, Window, canvas, div, point, prelude::*, px};
use loof_gpui_kit::playback::Playhead;
use loof_gpui_kit::preview_cards::{PREVIEW_HEIGHT, PreviewCards, PreviewChoice};
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, mix_hsla, tokens};
use loof_settings_model::effects::{Assignment, EffectInfo};

use super::mini_dock::neutral_icon;

/// The bundled Effect this page belongs to.
pub const EFFECT: &str = "gloof-weather";

/// The three parts: their switch, then their settings (manifest names), in the order the page shows
/// them.
pub const WIND: [&str; 4] = [
    "wind",
    "wind_intensity",
    "wind_frequency",
    "wind_variability",
];
pub const RAIN: [&str; 5] = [
    "rain",
    "rain_intensity",
    "rain_size",
    "rain_speed",
    "rain_impact",
];
pub const LIGHTNING: [&str; 5] = [
    "lightning",
    "lightning_flash",
    "lightning_bolt",
    "lightning_frequency",
    "lightning_tint",
];
/// Every setting the page knows; `lightning_color`, the primary of the Theme the light takes at
/// full Tint, is not shown.
pub const KNOWN: [&str; 15] = [
    "wind",
    "wind_intensity",
    "wind_frequency",
    "wind_variability",
    "rain",
    "rain_intensity",
    "rain_size",
    "rain_speed",
    "rain_impact",
    "lightning",
    "lightning_flash",
    "lightning_bolt",
    "lightning_frequency",
    "lightning_tint",
    "lightning_color",
];

/// The groups of the page: the Wind, the Rain and the Lightning, each led by its switch. The
/// surfaces it plays on follow in a part of their own (`carve::options::effect`).
pub fn blocks() -> Vec<super::Block> {
    let part = |title, params: &[&'static str]| super::Block {
        title: Some(title),
        help: None,
        params: params.to_vec(),
        dependents: false,
        switched: true,
        scope: false,
    };
    vec![
        part("Wind", &WIND),
        part("Rain", &RAIN),
        part("Lightning", &LIGHTNING),
    ]
}

/// The longest a card plays, ms.
pub const DEMO_MS: u32 = 6_000;
/// When the flash of Lightning's card strikes, ms into it.
const STRIKE_MS: f32 = 900.;

/// The Dock of the card: its left, top, width and height, px.
const DOCK: (f32, f32, f32, f32) = (3., 16., 58., 28.);
const ICON: f32 = 16.;

/// What a card plays: the settings of a part of the page, as shares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Preview {
    Rainy {
        intensity: f32,
        size: f32,
        speed: f32,
    },
    Lightning {
        intensity: f32,
    },
}

/// One drop on the card at one moment: where it is, its radius, how much of it shows, and where
/// its trail starts (its top).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drop {
    x: f32,
    y: f32,
    radius: f32,
    alpha: f32,
    trail_from: f32,
}

/// The most drops a card shows at once.
const DROPS: usize = 7;

/// A value in 0..1 from `n`, the same for the same `n`.
fn hash(n: f32) -> f32 {
    ((n * 12.9898).sin() * 43_758.547).rem_euclid(1.)
}

impl Preview {
    /// The Rain's card of the settings of `effect` on `surface` (the Effect's own level for
    /// `None`), or with `lightning` the Lightning's.
    pub fn of(
        effect: &EffectInfo,
        assignment: &Assignment,
        surface: Option<&str>,
        lightning: bool,
    ) -> Self {
        let percent = |name: &str| {
            effect
                .param(name)
                .and_then(|spec| spec.numeric_value(&assignment.value_of(surface, spec)))
                .map_or(0.5, |value| (value / 100.).clamp(0., 1.) as f32)
        };
        if lightning {
            Self::Lightning {
                intensity: percent("lightning_flash"),
            }
        } else {
            Self::Rainy {
                intensity: percent("rain_intensity"),
                size: percent("rain_size"),
                speed: percent("rain_speed"),
            }
        }
    }

    /// A value that changes when what the card draws changes.
    pub fn token(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        format!("{self:?}").hash(&mut hasher);
        hasher.finish()
    }

    /// The drops of Rainy's card `ms` into it (none at rest).
    fn drops(&self, ms: Option<f32>) -> Vec<Drop> {
        let (
            Self::Rainy {
                intensity,
                size,
                speed,
            },
            Some(ms),
        ) = (*self, ms)
        else {
            return Vec::new();
        };
        let count = (1. + intensity * (DROPS - 1) as f32).round() as usize;
        let seconds = ms / 1_000.;
        (0..count)
            .filter_map(|n| {
                let seed = n as f32 * 7.31;
                // The shader's scale: 0 a slow trickle, 1 four times faster than the old top.
                let period = (2.2 + 1.6 * hash(seed)) * (0.766 - 2.766 * speed * speed).exp2();
                let run = seconds / period + hash(seed + 1.);
                let life = run.fract();
                let cycle = run.floor();
                let x = DOCK.0 + 6. + (DOCK.2 - 12.) * hash(seed + cycle * 3.1 + 2.);
                let start = DOCK.1 + 3. + 6. * hash(seed + cycle * 5.7 + 3.);
                let radius = (0.9 + 1.6 * hash(seed + cycle + 4.)) * (0.6 + 0.9 * size);
                let grow = (life / 0.45).clamp(0., 1.).sqrt();
                let slide = ((life - 0.5) / 0.42).clamp(0., 1.).powi(2);
                let y = start + slide * (DOCK.1 + DOCK.3 - 2. - start);
                let alpha = 1. - ((life - 0.86) / 0.14).clamp(0., 1.);
                (grow > 0.).then_some(Drop {
                    x,
                    y,
                    radius: radius * grow,
                    alpha,
                    trail_from: start,
                })
            })
            .collect()
    }

    /// The light of Lightning's card `ms` into it, 0..1+: its flash and afterglow, times Intensity.
    fn light(&self, ms: Option<f32>) -> f32 {
        match (*self, ms) {
            (Self::Lightning { intensity }, Some(ms)) => {
                2. * intensity * loof_style::weather::flash_envelope((ms - STRIKE_MS) / 1_000.)
            }
            _ => 0.,
        }
    }

    /// The card: one, named after what it plays, which the page replays when a setting changes.
    pub fn cards(&self, id: gpui::ElementId, reduced: bool) -> PreviewCards {
        let preview = *self;
        let (value, label) = match preview {
            Self::Rainy { .. } => (DROPS_CARD, "Rain"),
            Self::Lightning { .. } => (FLASH, "Flash"),
        };
        // The name a capture freezes the card under (`carve-effect-weather-play:rain=rain@2600`).
        let name = match preview {
            Self::Rainy { .. } => RAIN[0],
            Self::Lightning { .. } => LIGHTNING[0],
        };
        let mut cards = PreviewCards::new(
            id,
            move |_index, head, _window: &mut Window, cx: &mut App| {
                let t = tokens(cx);
                let ms = match head {
                    Playhead::Playing(elapsed) => Some(elapsed.as_secs_f32() * 1_000.),
                    _ => None,
                };
                draw(preview.drops(ms), preview.light(ms), &t)
            },
        )
        .selected(value)
        .reduced(reduced)
        .preview_height(PREVIEW_HEIGHT)
        .replay(self.token())
        .choice(PreviewChoice::new(value, label).demo(DEMO_MS));
        if let Some(elapsed) = super::demo::frozen_card(EFFECT, name) {
            cards = cards.frozen(0, elapsed);
        }
        cards
    }
}

/// The values of the card of the Rain and of the Lightning.
const DROPS_CARD: &str = "rain";
const FLASH: &str = "flash";

/// The Dock and its two icons, the drops on it, and the light of a flash.
fn draw(drops: Vec<Drop>, light: f32, t: &Tokens) -> AnyElement {
    let ink = t.colors.text_muted;
    let flash = light.clamp(0., 1.);
    let sky = gpui::hsla(0.62, 0.9, 0.86, 1.);
    let dock = div()
        .absolute()
        .left(px(DOCK.0))
        .top(px(DOCK.1))
        .w(px(DOCK.2))
        .h(px(DOCK.3))
        .rounded(px(9.))
        .bg(mix_hsla(
            sky,
            60. * flash,
            mix_hsla(t.colors.text_muted, 14., t.colors.raised),
        ))
        .border_1()
        .border_color(mix_hsla(sky, 100. * flash, alpha_hsla(ink, 0.3)));
    let icons = div()
        .absolute()
        .left(px(DOCK.0))
        .top(px(DOCK.1))
        .w(px(DOCK.2))
        .h(px(DOCK.3))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .child(neutral_icon(ICON, t))
        .child(neutral_icon(ICON, t));
    let wet = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let at = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            for drop in &drops {
                if drop.y - drop.trail_from > 1. {
                    let mut trail = PathBuilder::stroke(px(drop.radius.max(0.8)));
                    trail.move_to(at(drop.x, drop.trail_from));
                    trail.line_to(at(drop.x, drop.y));
                    if let Ok(path) = trail.build() {
                        window.paint_path(path, alpha_hsla(ink, 0.18 * drop.alpha));
                    }
                }
                let mut body = PathBuilder::fill();
                let steps = 12;
                for step in 0..=steps {
                    let angle = step as f32 / steps as f32 * std::f32::consts::TAU;
                    let p = at(
                        drop.x + drop.radius * angle.cos(),
                        drop.y + drop.radius * angle.sin(),
                    );
                    if step == 0 {
                        body.move_to(p);
                    } else {
                        body.line_to(p);
                    }
                }
                if let Ok(path) = body.build() {
                    window.paint_path(path, alpha_hsla(ink, 0.55 * drop.alpha));
                }
                // The light it catches at its top left.
                let glint = drop.radius * 0.35;
                window.paint_quad(gpui::fill(
                    gpui::Bounds::new(
                        at(drop.x - drop.radius * 0.45, drop.y - drop.radius * 0.5),
                        gpui::size(px(glint), px(glint)),
                    ),
                    alpha_hsla(gpui::white(), 0.8 * drop.alpha),
                ));
            }
            // The filament of a flash, across the Dock while the light is strong.
            if flash > 0.25 {
                let mut bolt = PathBuilder::stroke(px(1.2));
                let points = [
                    (DOCK.0 + 8., DOCK.1),
                    (DOCK.0 + 18., DOCK.1 + 9.),
                    (DOCK.0 + 15., DOCK.1 + 13.),
                    (DOCK.0 + 30., DOCK.1 + 19.),
                    (DOCK.0 + 27., DOCK.1 + 23.),
                    (DOCK.0 + 40., DOCK.1 + DOCK.3),
                ];
                bolt.move_to(at(points[0].0, points[0].1));
                for (x, y) in &points[1..] {
                    bolt.line_to(at(*x, *y));
                }
                if let Ok(path) = bolt.build() {
                    window.paint_path(path, alpha_hsla(gpui::white(), flash));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    div()
        .size_full()
        .relative()
        .child(dock)
        .child(icons)
        .child(wet)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wind, Rain and Lightning each lead their group with their switch; the Docks close the page;
    /// the colour of the light is known but not shown.
    #[test]
    fn the_page_has_a_group_per_part_led_by_its_switch() {
        let page = blocks();
        let titles: Vec<_> = page.iter().map(|block| block.title).collect();
        assert_eq!(titles, [Some("Wind"), Some("Rain"), Some("Lightning")]);
        for (block, switch) in page.iter().zip(["wind", "rain", "lightning"]) {
            assert!(block.switched && !block.dependents && !block.scope);
            assert_eq!(block.params[0], switch);
        }
        let shown: Vec<_> = page.iter().flat_map(|block| block.params.clone()).collect();
        assert!(!shown.contains(&"lightning_color"));
        assert!(
            KNOWN
                .iter()
                .all(|name| *name == "lightning_color" || shown.contains(name))
        );
    }

    fn rain(intensity: f32) -> Preview {
        Preview::Rainy {
            intensity,
            size: 0.5,
            speed: 0.5,
        }
    }

    #[test]
    fn rain_falls_on_the_card_and_rests_dry() {
        assert!(rain(0.5).drops(None).is_empty());
        let shown = (0..DEMO_MS / 100)
            .map(|step| rain(0.5).drops(Some(step as f32 * 100.)).len())
            .max()
            .unwrap_or(0);
        assert!(shown >= 2, "{shown}");
    }

    #[test]
    fn more_intensity_brings_more_drops() {
        let most = |preview: Preview| {
            (0..DEMO_MS / 100)
                .map(|step| preview.drops(Some(step as f32 * 100.)).len())
                .max()
                .unwrap_or(0)
        };
        assert!(most(rain(1.)) > most(rain(0.)));
    }

    #[test]
    fn drops_slide_down_and_stay_on_the_dock() {
        let preview = rain(1.);
        for step in 0..DEMO_MS / 50 {
            for drop in preview.drops(Some(step as f32 * 50.)) {
                assert!(drop.y >= drop.trail_from - 0.01);
                assert!(drop.y <= DOCK.1 + DOCK.3, "{drop:?}");
                assert!((DOCK.0..=DOCK.0 + DOCK.2).contains(&drop.x), "{drop:?}");
            }
        }
    }

    #[test]
    fn the_card_flashes_after_a_moment_as_bright_as_intensity() {
        let soft = Preview::Lightning { intensity: 0.2 };
        let hard = Preview::Lightning { intensity: 1. };
        assert_eq!(hard.light(None), 0.);
        assert_eq!(hard.light(Some(STRIKE_MS - 300.)), 0.);
        assert!(hard.light(Some(STRIKE_MS)) > 1.);
        assert!(hard.light(Some(STRIKE_MS)) > 3. * soft.light(Some(STRIKE_MS)));
        assert!(hard.light(Some(DEMO_MS as f32 - 10.)) < 0.05);
    }

    #[test]
    fn a_setting_changes_the_token() {
        assert_ne!(rain(0.5).token(), rain(0.6).token());
    }
}
