//! The sliders a caller puts in the editor of the Theme list in place of the alpha: the veil
//! of Acrylic and Thin is a color with a `Strength` and a `Depth`, chosen together. The logic,
//! without a window: the values, the keys, what the swatches and the footer say.
//!
//! A slider holds a number between `min` and `max`, on `step`s. Nothing is final before OK, as for
//! the color: [`ColorPicker::on_preview_values`](super::ColorPicker::on_preview_values) receives the
//! values at each change, [`ColorPicker::on_accept_values`](super::ColorPicker::on_accept_values) at
//! OK, and Cancel gives back the values of the opening.

use gpui::{Rgba, SharedString};

use super::choice::percent_text;

/// The height of a slider in the editor: its line (label and value) and its strip.
pub(super) const SLIDER_LINE: f32 = 16.;
pub(super) const SLIDER_GAP: f32 = 4.;

/// How the strip of a slider is painted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SliderTrack {
    /// How much of the color covers what is under it: the color from transparent to opaque over a
    /// checkerboard. The swatches (trigger, before and now) show the color at this value: it stands
    /// for the alpha the picker does not offer.
    #[default]
    Coverage,
    /// How deep the glass goes in the color: from a light grey to a deep shade of the color.
    Depth,
}

/// A slider of the editor (see the [module documentation](self)).
#[derive(Clone, Debug, PartialEq)]
pub struct PickerSlider {
    /// `Strength`, `Depth`.
    pub label: SharedString,
    /// The value at the caller's draw, between `min` and `max`.
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub track: SliderTrack,
}

impl PickerSlider {
    /// A fraction from 0 to 1 on whole percentages, painted as a [`SliderTrack::Coverage`].
    pub fn new(label: impl Into<SharedString>, value: f32) -> Self {
        Self {
            label: label.into(),
            value,
            min: 0.,
            max: 1.,
            step: 0.01,
            track: SliderTrack::Coverage,
        }
    }

    pub fn range(mut self, min: f32, max: f32) -> Self {
        self.min = min.min(max);
        self.max = max.max(min);
        self
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step.abs();
        self
    }

    pub fn track(mut self, track: SliderTrack) -> Self {
        self.track = track;
        self
    }

    fn span(&self) -> f32 {
        (self.max - self.min).max(f32::EPSILON)
    }

    /// `value` brought into the range, on a step.
    pub fn snap(&self, value: f32) -> f32 {
        let value = value.clamp(self.min, self.max);
        if self.step <= 0. {
            return value;
        }
        let steps = ((value - self.min) / self.step).round();
        (self.min + steps * self.step).clamp(self.min, self.max)
    }

    /// Where `value` is on the strip, from 0 (left) to 1 (right).
    pub fn position(&self, value: f32) -> f32 {
        ((value - self.min) / self.span()).clamp(0., 1.)
    }

    /// The value at the place `x` of the strip (0 to 1), on a step.
    pub fn value_at(&self, x: f32) -> f32 {
        self.snap(self.min + x.clamp(0., 1.) * self.span())
    }

    /// The keys of the strip: one step with the arrows, ten with Shift; Home and End at the bounds.
    /// `None` for another key, or when the value does not move.
    pub fn key(&self, value: f32, key: &str, big: bool) -> Option<f32> {
        let step = if self.step > 0. {
            self.step
        } else {
            self.span() / 100.
        };
        let step = if big { step * 10. } else { step };
        let next = match key {
            "left" | "down" => self.snap(value - step),
            "right" | "up" => self.snap(value + step),
            "home" => self.min,
            "end" => self.max,
            _ => return None,
        };
        ((next - value).abs() > f32::EPSILON).then_some(next)
    }

    /// What the slider says of `value`: `35 %` for a fraction from 0 to 1, the number otherwise.
    pub fn readout(&self, value: f32) -> String {
        if self.min == 0. && self.max == 1. {
            return percent_text(value);
        }
        let rounded = (value * 100.).round() / 100.;
        let text = format!("{rounded:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// The alpha the swatches show: the value of the first [`SliderTrack::Coverage`] slider. `None`
/// when there is none.
pub fn coverage(sliders: &[PickerSlider], values: &[f32]) -> Option<f32> {
    sliders
        .iter()
        .zip(values)
        .find(|(slider, _)| slider.track == SliderTrack::Coverage)
        .map(|(slider, value)| slider.position(*value))
}

/// `color` as a swatch shows it: at the coverage of the sliders when there is one.
pub fn tinted(color: Rgba, coverage: Option<f32>) -> Rgba {
    match coverage {
        Some(alpha) => Rgba { a: alpha, ..color },
        None => color,
    }
}

/// `35 % · 25 %`: what the sliders say, in their order. Empty without sliders.
pub fn summary(sliders: &[PickerSlider], values: &[f32]) -> String {
    sliders
        .iter()
        .zip(values)
        .map(|(slider, value)| slider.readout(*value))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The values are those of the opening: OK has nothing of the sliders to write.
pub fn same_values(before: &[f32], now: &[f32]) -> bool {
    before.len() == now.len()
        && before
            .iter()
            .zip(now)
            .all(|(before, now)| (before - now).abs() < 1e-4)
}

/// The deep shade a [`SliderTrack::Depth`] strip ends on: the color at a third of its light.
pub(super) fn deep(color: Rgba) -> Rgba {
    Rgba {
        r: color.r * 0.35,
        g: color.g * 0.35,
        b: color.b * 0.35,
        a: 1.,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::rgb;

    fn strength() -> PickerSlider {
        PickerSlider::new("Strength", 0.35)
    }

    fn depth() -> PickerSlider {
        PickerSlider::new("Depth", 0.25).track(SliderTrack::Depth)
    }

    #[test]
    fn a_slider_holds_a_fraction_on_whole_percentages_by_default() {
        let slider = strength();
        assert_eq!((slider.min, slider.max), (0., 1.));
        assert!((slider.value_at(0.354) - 0.35).abs() < 1e-6);
        assert_eq!(slider.value_at(-1.), 0.);
        assert_eq!(slider.value_at(2.), 1.);
        assert!((slider.position(0.25) - 0.25).abs() < 1e-6);
        assert_eq!(slider.readout(0.35), "35 %");
    }

    #[test]
    fn a_slider_of_another_range_says_its_number() {
        let slider = PickerSlider::new("Radius", 4.).range(0., 24.).step(0.5);
        assert!((slider.position(12.) - 0.5).abs() < 1e-6);
        // 0.52 of 24 is 12.48: the nearest half step.
        assert!((slider.value_at(0.52) - 12.5).abs() < 1e-6);
        assert_eq!(slider.readout(12.5), "12.5");
        assert_eq!(slider.readout(4.), "4");
    }

    #[test]
    fn the_keys_move_a_step_ten_with_shift_and_reach_the_bounds() {
        let slider = strength();
        let near = |got: Option<f32>, want: f32| got.is_some_and(|got| (got - want).abs() < 1e-5);
        assert!(near(slider.key(0.35, "right", false), 0.36));
        assert!(near(slider.key(0.35, "down", true), 0.25));
        assert!(near(slider.key(0.35, "home", false), 0.));
        assert!(near(slider.key(0.35, "end", false), 1.));
        assert_eq!(slider.key(1., "right", false), None, "already at the end");
        assert_eq!(slider.key(0.35, "tab", false), None);
    }

    #[test]
    fn the_swatches_show_the_color_at_its_coverage_and_never_at_its_depth() {
        let sliders = [strength(), depth()];
        let values = [0.35, 0.25];
        assert_eq!(coverage(&sliders, &values), Some(0.35));
        assert!((tinted(rgb(0x58506e), Some(0.35)).a - 0.35).abs() < 1e-6);
        assert_eq!(coverage(&[depth()], &[0.8]), None, "a depth is no alpha");
        assert_eq!(tinted(rgb(0x58506e), None).a, 1.);
    }

    #[test]
    fn the_footer_says_the_values_in_their_order_and_ok_sees_a_change() {
        let sliders = [strength(), depth()];
        assert_eq!(summary(&sliders, &[0.35, 0.25]), "35 % · 25 %");
        assert_eq!(summary(&[], &[]), "");
        assert!(same_values(&[0.35, 0.25], &[0.35, 0.25]));
        assert!(!same_values(&[0.35, 0.25], &[0.36, 0.25]));
        assert!(!same_values(&[0.35], &[0.35, 0.25]));
    }

    #[test]
    fn a_depth_ends_on_a_deep_shade_of_the_color() {
        let shade = deep(rgb(0xffffff));
        assert!((shade.r - 0.35).abs() < 1e-6 && shade.a == 1.);
    }
}
