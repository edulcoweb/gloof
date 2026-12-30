//! `Reader` shared by the `Theme`s (Bar/Dock/Popup), `materials::glass_from_style` and
//! `icon_filter::IconFilter::from_style`: the sole point for reading a `loof_style::Style`, indexed
//! by canonical id. In test, it records each id read for the
//! "declared ⇔ read" test (`Registry::consumers` of the slice == ids actually read).

use loof_style::{
    DockExtent, DockLiquid, GlassMotionPatterns, GlassMotionTarget, IconPack, Material, Rgba,
    Shadow, Style, Value,
};

use crate::dock::CubicBezier;

// Ids read by a `Reader`, whatever the instance: a global track (test only) rather
// than a per-instance field, so that `Theme::from_style` and the functions it calls
// internally (`glass::Glass::from_style`, `icon_filter::IconFilter::from_style`, each with its own
// `Reader`) accumulate into the same set — the one the "declared ⇔ read" test compares to the
// derived slice. See `test_support::{clear_read_ids, read_ids}`.
#[cfg(test)]
thread_local! {
    static READ_IDS: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

#[cfg(test)]
pub mod test_support {
    /// Empties the track before a scenario.
    pub fn clear_read_ids() {
        super::READ_IDS.with_borrow_mut(|ids| ids.clear());
    }

    /// Ids accumulated by all the `Reader`s built since the last `clear_read_ids`.
    pub fn read_ids() -> std::collections::HashSet<String> {
        super::READ_IDS.with_borrow(|ids| ids.clone())
    }
}

pub struct Reader<'a> {
    style: &'a Style,
}

impl<'a> Reader<'a> {
    pub fn new(style: &'a Style) -> Self {
        Self { style }
    }

    /// The underlying `Style`, for a callee that builds its own `Reader` (e.g. `glass::Glass::
    /// from_style`, called once per surface with its own tracked reads).
    pub fn style(&self) -> &'a Style {
        self.style
    }

    #[cfg(test)]
    fn record(&self, id: &str) {
        READ_IDS.with_borrow_mut(|ids| {
            ids.insert(id.to_owned());
        });
    }
    #[cfg(not(test))]
    fn record(&self, _id: &str) {}

    fn get(&self, id: &str) -> Option<Value> {
        self.record(id);
        self.style.get(id)
    }

    /// Whether something above the registry defaults (a Theme, an Effect) sets `id`: a setting that
    /// follows another one until it is written reads as such.
    pub fn written(&self, id: &str) -> bool {
        self.record(id);
        self.style
            .values
            .get(id)
            .is_some_and(|resolved| resolved.origin != loof_style::Origin::Registry)
    }

    pub fn length(&self, id: &str, fallback: f32) -> f32 {
        match self.get(id) {
            Some(Value::Length(value)) if value.is_finite() => value,
            _ => fallback,
        }
    }
    pub fn number(&self, id: &str, fallback: f32) -> f32 {
        match self.get(id) {
            Some(Value::Number(value)) if value.is_finite() => value,
            _ => fallback,
        }
    }
    /// `Kind::Duration` (the Surfaces animation durations became
    /// `Duration`, the registry is the authority — see `loof_registry::Kind`).
    pub fn duration(&self, id: &str, fallback: f32) -> f32 {
        match self.get(id) {
            Some(Value::Duration(value)) if value.is_finite() => value,
            _ => fallback,
        }
    }
    pub fn color(&self, id: &str, fallback: Rgba) -> Rgba {
        match self.get(id) {
            Some(Value::Color(value)) => value,
            _ => fallback,
        }
    }
    /// A colour that may also be `auto` (`value_type = "auto-color"`): `None` is `auto`, and
    /// also what a style that lacks the id gives.
    pub fn auto_color(&self, id: &str) -> Option<Rgba> {
        match self.get(id) {
            Some(Value::AutoColor(value)) => value,
            _ => None,
        }
    }
    /// The veil of the Acrylic and Thin system materials: the color is opaque (its alpha
    /// is dropped), the strength and depth are clamped to `0..=1`.
    pub fn veil(
        &self,
        tokens: loof_style::glass::Veil,
        fallback: loof_shell_native::material_surface::SystemVeil,
    ) -> loof_shell_native::material_surface::SystemVeil {
        let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
        let base = fallback.color;
        let color = self.color(
            tokens.color.id,
            Rgba::new(
                f32::from(base.0) / 255.,
                f32::from(base.1) / 255.,
                f32::from(base.2) / 255.,
                1.,
            ),
        );
        loof_shell_native::material_surface::SystemVeil {
            color: (channel(color.r), channel(color.g), channel(color.b)),
            strength: self
                .number(tokens.strength.id, fallback.strength)
                .clamp(0., 1.),
            depth: self.number(tokens.depth.id, fallback.depth).clamp(0., 1.),
        }
    }
    pub fn material(&self, id: &str, fallback: Material) -> Material {
        match self.get(id) {
            Some(Value::Material(value)) => value,
            _ => fallback,
        }
    }
    pub fn easing(&self, id: &str, fallback: CubicBezier) -> CubicBezier {
        match self.get(id) {
            Some(Value::Easing(e)) => CubicBezier(e.0, e.1, e.2, e.3),
            _ => fallback,
        }
    }
    pub fn shadow(&self, id: &str, fallback: Shadow) -> Shadow {
        match self.get(id) {
            Some(Value::Shadow(value)) => value,
            _ => fallback,
        }
    }
    pub fn dock_extent(&self, id: &str, fallback: DockExtent) -> DockExtent {
        match self.get(id) {
            Some(Value::DockExtent(value)) => value,
            _ => fallback,
        }
    }
    /// The liquid the Dock's icons float on (`dock.motion.liquid.character`).
    pub fn dock_liquid(&self, id: &str, fallback: DockLiquid) -> DockLiquid {
        match self.get(id) {
            Some(Value::DockLiquid(value)) => value,
            _ => fallback,
        }
    }
    /// The free icon a module draws in every state (`modules.<type>.icon`), `None` when it follows its
    /// pack.
    pub fn icon_key(&self, id: &str) -> Option<loof_style::IconKey> {
        match self.get(id) {
            Some(Value::IconKey(key)) => key,
            _ => None,
        }
    }
    pub fn icon_pack(&self, id: &str, fallback: IconPack) -> IconPack {
        match self.get(id) {
            Some(Value::IconPack(value)) => value,
            _ => fallback,
        }
    }
    /// The patterns Chromatic motion follows together.
    pub fn glass_motion_patterns(
        &self,
        id: &str,
        fallback: GlassMotionPatterns,
    ) -> GlassMotionPatterns {
        match self.get(id) {
            Some(Value::GlassMotionPattern(value)) => value,
            _ => fallback,
        }
    }
    pub fn glass_motion_target(&self, id: &str, fallback: GlassMotionTarget) -> GlassMotionTarget {
        match self.get(id) {
            Some(Value::GlassMotionTarget(value)) => value,
            _ => fallback,
        }
    }
}

/// "Declared ⇔ read" test: for each slice, the set of ids actually read by its
/// `from_style`s (through the shared `Reader` above) must equal the set of ids derived from the
/// registry by `consumers` (`loof_style::{bar,dock,popup}::tokens`). A difference reveals either an
/// id declared but never read by the host (incomplete render — fix the render), or an id read that
/// the registry does not attribute to this slice (`consumers` to fix, barring an obvious render
/// bug).
#[cfg(test)]
mod declared_vs_read {
    use super::test_support::{clear_read_ids, read_ids};
    use std::collections::HashSet;

    fn diff(slice: &str, expected: &HashSet<&str>, read: &HashSet<String>) {
        let read: HashSet<&str> = read.iter().map(String::as_str).collect();
        let not_read: Vec<&str> = expected.difference(&read).copied().collect();
        let not_declared: Vec<&str> = read.difference(expected).copied().collect();
        assert!(
            not_read.is_empty() && not_declared.is_empty(),
            "slice `{slice}`: declared but never read = {not_read:?}; read outside the slice = {not_declared:?}"
        );
    }

    #[test]
    fn every_declared_bar_id_is_read() {
        clear_read_ids();
        let style = loof_style::bar::defaults();
        let _ = crate::bar_theme::Theme::from_style(&style);
        let _ = crate::materials::glass_from_style(&style);
        for tokens in [
            loof_style::bar::application_icon(),
            loof_style::bar::tray_icon(),
            loof_style::bar::active_window_icon(),
        ] {
            let _ = crate::icon_filter::IconFilter::from_style(
                &style,
                &tokens,
                crate::icon_filter::Ground {
                    background: loof_style::Rgba::TRANSPARENT,
                    text: loof_style::Rgba::TRANSPARENT,
                },
            );
        }
        let expected: HashSet<&str> = loof_style::bar::tokens().iter().map(|t| t.id).collect();
        diff("bar", &expected, &read_ids());
    }

    #[test]
    fn every_declared_dock_id_is_read() {
        clear_read_ids();
        let style = loof_style::dock::defaults();
        let _ = crate::dock_theme::Theme::from_style(&style);
        let _ = crate::materials::dock_glass_from_style(&style);
        let _ = crate::dock_theme::organic(&style);
        let _ = crate::dock_theme::magnification(&style);
        let _ = crate::dock_theme::liquid(&style);
        let theme = crate::dock_theme::Theme::from_style(&style);
        let _ = crate::dock::application_icon_filter(&style, &theme);
        let _ = crate::dock::tray_icon_filter(&style, &theme);
        let expected: HashSet<&str> = loof_style::dock::tokens().iter().map(|t| t.id).collect();
        diff("dock", &expected, &read_ids());
    }

    #[test]
    fn every_declared_popup_id_is_read() {
        clear_read_ids();
        let style = loof_style::popup::defaults();
        let _ = crate::popup_theme::Theme::from_style(&style);
        let _ = crate::materials::glass_from_style(&style);
        let expected: HashSet<&str> = loof_style::popup::tokens().iter().map(|t| t.id).collect();
        diff("popup", &expected, &read_ids());
    }
}
