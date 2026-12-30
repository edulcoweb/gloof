//! The Rain and the Lightning of the Effect Weather as the surfaces read them: their
//! settings, present only where the Effect applies and each part is on ([`Rainy::from_style`],
//! [`Lightning::from_style`], and `for_popup`), and the [`Weather`] a material draws with. Its Wind
//! is [`crate::windy`].
//!
//! Both are drawn by the glass pass of a material: the Rain lays drops on the glass (or the blur),
//! each a small lens that grows, slides and clears the blur along its trail, pushed by the wind;
//! the Lightning strikes at random across the whole desktop, from the wall clock, so that every
//! surface sees the same bolt at the same instant, crossed by it or lit from afar. Pure f32 maths,
//! nothing allocated.

use crate::derive::token_by_id;
use crate::popup_motion::PresentationKind;
use crate::resolve::{Style, Token};
use crate::value::Value;

/// The settings of the Rain, each `0..=1` (the registry gives them in percent).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rainy {
    /// How many drops fall; 0: none.
    pub intensity: f32,
    /// How big they grow.
    pub size: f32,
    /// How fast they form and slide.
    pub speed: f32,
    /// How hard they hit the glass.
    pub impact: f32,
}

/// The settings of the Lightning, each `0..=1` but `color`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lightning {
    /// How bright the light of a strike is on the surfaces; 0: none.
    pub flash: f32,
    /// How bright the bolt is where it crosses a surface.
    pub bolt: f32,
    /// How often it strikes.
    pub frequency: f32,
    /// How much its light takes `color`.
    pub tint: f32,
    /// The colour of the light at full tint, linear-ish sRGB 0..1 (the primary of the Theme).
    pub color: [f32; 3],
}

/// The ids of a part of the Effect a surface reads: its switch, its settings, then
/// `[flyout, panel, overlay]`, `1` for a Presentation the Effect applies to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeatherTokens {
    pub on: Token,
    pub settings: Vec<Token>,
    pub applies: [Token; 3],
}

fn ids_of(part: &str, settings: &[&str]) -> WeatherTokens {
    let id = |suffix: &str| token_by_id(&format!("effects.weather.{suffix}"));
    WeatherTokens {
        on: id(part),
        settings: settings
            .iter()
            .map(|name| id(&format!("{part}-{name}")))
            .collect(),
        applies: [id("flyout"), id("panel"), id("overlay")],
    }
}

/// The value of `token` in `style` as a share (its percent / 100), held within 0..1.
fn percent(style: &Style, token: Token) -> Option<f32> {
    match style.get(token.id)? {
        Value::Number(value) if value.is_finite() => Some(unit(value / 100.)),
        _ => None,
    }
}

/// Is the switch `token` of a part of the Effect on in `style`? Off while it is absent: the Effect
/// does not apply.
pub(crate) fn switched_on(style: &Style, token: Token) -> bool {
    matches!(style.get(token.id), Some(Value::Number(value)) if value >= 0.5)
}

/// Whether the Effect whose tokens are `ids` applies to the popups of `kind` in `style`.
fn applies_to(style: &Style, ids: &WeatherTokens, kind: PresentationKind) -> bool {
    switched_on(style, ids.applies[kind.index()])
}

fn unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0., 1.)
    } else {
        0.
    }
}

impl Rainy {
    /// The registry's defaults, 50 % each.
    pub const DEFAULT: Self = Self {
        intensity: 0.5,
        size: 0.5,
        speed: 0.5,
        impact: 0.3,
    };

    /// The Rain's tokens: its switch, Intensity, Size, Speed, Impact, then the popups.
    pub fn ids() -> WeatherTokens {
        ids_of("rain", &["intensity", "size", "speed", "impact"])
    }

    /// The Rain's settings on a Bar or a Dock drawn with `style`, or `None` while the Effect does
    /// not apply there (its tokens are absent), the Rain is off or no drop falls.
    pub fn from_style(style: &Style) -> Option<Self> {
        let ids = Self::ids();
        if !switched_on(style, ids.on) {
            return None;
        }
        let rainy = Self {
            intensity: percent(style, ids.settings[0])?,
            size: percent(style, ids.settings[1]).unwrap_or(Self::DEFAULT.size),
            speed: percent(style, ids.settings[2]).unwrap_or(Self::DEFAULT.speed),
            impact: percent(style, ids.settings[3]).unwrap_or(Self::DEFAULT.impact),
        };
        (rainy.intensity > 0.).then_some(rainy)
    }

    /// The Rain's settings on the popups of `kind`, or `None` where it does not apply.
    pub fn for_popup(style: &Style, kind: PresentationKind) -> Option<Self> {
        applies_to(style, &Self::ids(), kind)
            .then(|| Self::from_style(style))
            .flatten()
    }
}

impl Lightning {
    /// The registry's defaults: 50 % each, no tint, the default primary.
    pub const DEFAULT: Self = Self {
        flash: 0.5,
        bolt: 0.5,
        frequency: 0.5,
        tint: 0.,
        color: [0.72, 0.33, 0.79],
    };

    /// The Lightning's tokens: its switch, Flash, Bolt, Frequency, Tint, Color, then the popups.
    pub fn ids() -> WeatherTokens {
        ids_of(
            "lightning",
            &["flash", "bolt", "frequency", "tint", "color"],
        )
    }

    /// The Lightning's settings on a Bar or a Dock drawn with `style`, or `None` while the Effect
    /// does not apply there, the Lightning is off or strikes with no light at all.
    pub fn from_style(style: &Style) -> Option<Self> {
        let ids = Self::ids();
        if !switched_on(style, ids.on) {
            return None;
        }
        let color = match style.get(ids.settings[4].id) {
            Some(Value::Color(color)) => [color.r, color.g, color.b].map(unit),
            _ => Self::DEFAULT.color,
        };
        let lightning = Self {
            flash: percent(style, ids.settings[0])?,
            bolt: percent(style, ids.settings[1]).unwrap_or(Self::DEFAULT.bolt),
            frequency: percent(style, ids.settings[2]).unwrap_or(Self::DEFAULT.frequency),
            tint: percent(style, ids.settings[3]).unwrap_or(Self::DEFAULT.tint),
            color,
        };
        (lightning.flash > 0. || lightning.bolt > 0.).then_some(lightning)
    }

    /// The Lightning's settings on the popups of `kind`, or `None` where it does not apply.
    pub fn for_popup(style: &Style, kind: PresentationKind) -> Option<Self> {
        applies_to(style, &Self::ids(), kind)
            .then(|| Self::from_style(style))
            .flatten()
    }

    /// The colour of its light: white, toward `color` as far as `tint`.
    pub fn light(&self) -> [f32; 3] {
        let tint = unit(self.tint);
        self.color.map(|channel| 1. + (unit(channel) - 1.) * tint)
    }
}

/// The optional tokens of the Effect `gloof-weather` (`effects.weather.*`): absent from a surface's
/// style while the Effect does not apply to it.
pub fn tokens() -> &'static [Token] {
    crate::derive::weather_tokens()
}

/// What a material draws of the weather: the drops of the Rain and the strikes of the Lightning,
/// each `0..=1`, all zero for none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weather {
    pub rain: f32,
    pub drop_size: f32,
    pub drop_speed: f32,
    /// How hard a drop hits the glass: the ripple and the spray around where it lands.
    pub drop_impact: f32,
    /// The light a strike throws on the surface.
    pub lightning: f32,
    /// The brightness of the bolt where it crosses the surface.
    pub bolt: f32,
    pub flashes: f32,
    /// The colour of the light of a strike.
    pub light: [f32; 3],
}

impl Default for Weather {
    fn default() -> Self {
        Self::CLEAR
    }
}

/// The length of a slot of Lightning, s: at most one strike in each, at a moment drawn from the
/// slot's number. The shader reads the same.
pub const FLASH_SLOT: f32 = 7.;

/// What the shader reads of the weather (`glass_pass`): see [`Weather::constants`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeatherConstants {
    /// Rain, lightning (flash), the time within the shader's period, flashes (frequency).
    pub weather: [f32; 4],
    /// Drop size, drop speed: the last two of `weather_frame`; then drop impact, `weather_drop.x`.
    pub drops: [f32; 3],
    /// The colour of the light, then the bolt.
    pub light: [f32; 4],
}

impl Weather {
    /// No rain, no lightning.
    pub const CLEAR: Self = Self {
        rain: 0.,
        drop_size: 0.5,
        drop_speed: 0.5,
        drop_impact: 0.3,
        lightning: 0.,
        bolt: 0.,
        flashes: 0.5,
        light: [1.; 3],
    };

    /// The weather of the parts that are on: `None` for one that is off or does not apply.
    pub fn of(rainy: Option<Rainy>, lightning: Option<Lightning>) -> Self {
        let mut weather = Self::CLEAR;
        if let Some(rainy) = rainy {
            weather.rain = unit(rainy.intensity);
            weather.drop_size = unit(rainy.size);
            weather.drop_speed = unit(rainy.speed);
            weather.drop_impact = unit(rainy.impact);
        }
        if let Some(lightning) = lightning {
            weather.lightning = unit(lightning.flash);
            weather.bolt = unit(lightning.bolt);
            weather.flashes = unit(lightning.frequency);
            weather.light = lightning.light();
        }
        weather
    }

    /// Whether it rains on Bar and Dock drawn with `style`, or strikes.
    pub fn from_style(style: &Style) -> Self {
        Self::of(Rainy::from_style(style), Lightning::from_style(style))
    }

    /// The same for the popups of `kind`.
    pub fn for_popup(style: &Style, kind: PresentationKind) -> Self {
        Self::of(
            Rainy::for_popup(style, kind),
            Lightning::for_popup(style, kind),
        )
    }

    /// Does anything fall or strike?
    pub fn is_on(&self) -> bool {
        self.rain > 0. || self.lightning > 0. || self.bolt > 0.
    }

    /// The weather `progress` of the way from this one to `to`.
    pub fn blended(self, to: Self, progress: f32) -> Self {
        let mix = |from: f32, to: f32| from + (to - from) * progress;
        Self {
            rain: mix(self.rain, to.rain),
            drop_size: mix(self.drop_size, to.drop_size),
            drop_speed: mix(self.drop_speed, to.drop_speed),
            drop_impact: mix(self.drop_impact, to.drop_impact),
            lightning: mix(self.lightning, to.lightning),
            bolt: mix(self.bolt, to.bolt),
            flashes: mix(self.flashes, to.flashes),
            light: [0, 1, 2].map(|i| mix(self.light[i], to.light[i])),
        }
    }

    /// The weather as the shader reads it at `time`, seconds of the wall clock
    /// ([`crate::wind::now`]). All zero without any.
    pub fn constants(&self, time: f64) -> WeatherConstants {
        if !self.is_on() || !time.is_finite() {
            return WeatherConstants::default();
        }
        let time = time.rem_euclid(crate::wind::SHADER_PERIOD) as f32;
        let [r, g, b] = self.light.map(unit);
        WeatherConstants {
            weather: [
                unit(self.rain),
                unit(self.lightning),
                time,
                unit(self.flashes),
            ],
            drops: [
                unit(self.drop_size),
                unit(self.drop_speed),
                unit(self.drop_impact),
            ],
            light: [r, g, b, unit(self.bolt)],
        }
    }

    /// The chance that a slot of Lightning ([`FLASH_SLOT`]) holds a flash: from about one in ten
    /// (a flash every minute or so) to nine in ten.
    pub fn flash_chance(flashes: f32) -> f32 {
        0.1 + 0.8 * unit(flashes)
    }
}

/// The hash of the shader (`wind_hash`), so that what is drawn of Lightning can be known here.
pub fn shader_hash(cell: [f32; 2]) -> f32 {
    let frac = |v: f32| v - v.floor();
    let x = cell[0] - 256. * (cell[0] / 256.).floor();
    let y = cell[1] - 256. * (cell[1] / 256.).floor();
    let mut p = [frac(x * 0.1031 + 0.13), frac(y * 0.1137 + 0.71)];
    let d = p[0] * (p[1] + 33.33) + p[1] * (p[0] + 33.33);
    p[0] += d;
    p[1] += d;
    frac((p[0] + p[1]) * p[0])
}

/// When the flashes of Lightning at `flashes` (its Frequency) start, s, from `from` until `until`,
/// as the shader draws them: at most one in each slot of [`FLASH_SLOT`].
pub fn flashes(flashes: f32, from: f32, until: f32) -> Vec<f32> {
    let mut starts = Vec::new();
    let mut n = (from / FLASH_SLOT).floor();
    while n * FLASH_SLOT < until {
        if shader_hash([n, 3.7]) <= Weather::flash_chance(flashes) {
            let start = n * FLASH_SLOT + 4. * shader_hash([n, 9.1]);
            if (from..until).contains(&start) {
                starts.push(start);
            }
        }
        n += 1.;
    }
    starts
}

/// The light of a flash `since` s after it struck: two strikes, then an afterglow; about 0..1.8.
pub fn flash_envelope(since: f32) -> f32 {
    if !(0. ..=4.).contains(&since) {
        return 0.;
    }
    let a = since / 0.05;
    let b = (since - 0.2) / 0.06;
    (-a * a).exp() + 0.8 * (-b * b).exp() + 0.35 * (-since / 0.6).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_weather_writes_nothing_for_the_shader() {
        assert_eq!(Weather::CLEAR.constants(12.), WeatherConstants::default());
        let rain = Weather {
            rain: 0.5,
            ..Weather::CLEAR
        };
        let constants = rain.constants(crate::wind::SHADER_PERIOD + 2.5);
        assert_eq!(constants.weather, [0.5, 0., 2.5, 0.5]);
        assert_eq!(constants.drops, [0.5, 0.5, 0.3]);
        assert_eq!(constants.light, [1., 1., 1., 0.]);
        assert_eq!(rain.constants(f64::NAN), WeatherConstants::default());
    }

    #[test]
    fn the_effects_that_apply_make_the_weather() {
        let weather = Weather::of(
            Some(Rainy {
                intensity: 0.8,
                size: 2.,
                speed: f32::NAN,
                impact: 0.6,
            }),
            None,
        );
        assert_eq!(weather.rain, 0.8);
        assert_eq!(weather.drop_size, 1.);
        assert_eq!(weather.drop_speed, 0.);
        assert_eq!(weather.drop_impact, 0.6);
        assert_eq!(weather.lightning, 0.);
        assert!(weather.is_on());
        assert!(!Weather::of(None, None).is_on());
    }

    #[test]
    fn more_frequency_flashes_more_often() {
        let often = flashes(1., 0., 700.).len();
        let rare = flashes(0., 0., 700.).len();
        assert!(often > 3 * rare, "{often} > 3 × {rare}");
        assert!(rare >= 3 && often <= 100, "{rare}, {often}");
    }

    #[test]
    fn a_flash_strikes_twice_then_dies_away() {
        let first = flash_envelope(0.);
        let between = flash_envelope(0.11);
        let second = flash_envelope(0.2);
        assert!(
            first > between && second > between,
            "{first} {between} {second}"
        );
        assert!(flash_envelope(2.) < 0.05);
        assert_eq!(flash_envelope(-0.1), 0.);
    }

    #[test]
    fn blending_goes_from_one_weather_to_the_other() {
        let from = Weather::CLEAR;
        let to = Weather {
            rain: 1.,
            lightning: 0.6,
            ..Weather::CLEAR
        };
        assert_eq!(from.blended(to, 0.), from);
        assert_eq!(from.blended(to, 1.), to);
        assert_eq!(from.blended(to, 0.5).rain, 0.5);
    }
}
