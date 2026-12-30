//! Theme profile library for Settings.
//!
//! A Theme stores only the closed editable token projection already owned by Appearance. The real
//! CSS files remain the single user-editable runtime source; activating a
//! Theme surgically applies its values through the existing Settings transaction.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config;

/// Format 20: a Theme may carry its Effects' settings (`effects.<id>.*`), sparsely.
/// An older Theme has none and reads as it did: it follows the registry's defaults.
///
/// Format 21: the settings of Popup motion are those of its version 3, the score; a Theme of
/// format 20 that carries those of version 2 has them converted, once.
///
/// Format 22: Windy, Rainy and Lightning are the three parts of the Effect Weather. A Theme
/// that carries `effects.windy.*` (or `effects.rainy.*`, `effects.lightning.*`) has them renamed to
/// `effects.weather.*` through the former ids the registry keeps.
///
/// Format 23: the border of the Bar follows the Theme's. An older Theme that left it to its
/// former defaults has them written ([`crate::theme_bar_border`]).
pub(crate) const FORMAT_VERSION: u32 = 23;
const FIRST_SUPPORTED_FORMAT_VERSION: u32 = 1;
const STATE_FILE: &str = "library.toml";
const PROFILE_EXTENSION: &str = "toml";
const BASE_THEME_ID: &str = "gloof";
const THEME_DESCRIPTION_MAX: usize = 240;
const GLOOF_DESCRIPTION: &str = "The Theme gloof falls back on. Change it freely, it stays.";
/// What `gloof` said while it was protected.
const OLD_GLOOF_DESCRIPTION: &str = "The protected factory Theme shipped with gloof.";

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ThemeProfileKind {
    #[default]
    Base,
    Layer,
}

struct BundledThemePreset {
    id: &'static str,
    name: &'static str,
    author: &'static str,
    description: &'static str,
    source: &'static str,
    colors: &'static [(&'static str, &'static str)],
}

// Product baseline captured from the validated 2026-08-26 Gloof composition. Keeping this profile
// sparse preserves the factory Theme contract: tokens not listed here continue to follow the CSS
// schema defaults, while duplication produces the exact shipped visual baseline.
const GLOOF_THEME_OVERRIDES: &[(&str, &str)] = &[
    ("bar.frame.padding.left", "16px"),
    ("bar.frame.padding.right", "16px"),
    ("material.blur", "16px"),
    ("dock.frame.margin.bottom", "3px"),
    ("dock.items.gap", "20px"),
    ("dock.frame.padding.bottom", "10px"),
    ("dock.frame.padding.left", "16px"),
    ("dock.frame.padding.right", "16px"),
    ("dock.frame.padding.top", "6px"),
    ("surfaces.flyout.frame.radius", "{shape.radius}"),
    (
        "dock.modules.applications.indicators.focus.shadow.blur",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.focus.shadow.color",
        "color-mix(in srgb, {palette.primary.200} 0%, transparent)",
    ),
    ("dock.modules.applications.indicators.focus.width", "24px"),
    ("bar.layout.gap", "16px"),
    ("material.border.opacity", "0.4"),
    ("material.border.width", "0px"),
    ("material.opacity", "0.98"),
    ("material.shadow-opacity", "0.6"),
    (
        "dock.modules.applications.indicators.open-window.shadow.blur",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.open-window.shadow.color",
        "color-mix(in srgb, {palette.primary.500} 0%, transparent)",
    ),
    (
        "surfaces.overlay.background.color",
        "color-mix(in srgb, {palette.plane.surface} calc({material.shadow-opacity} * 100%), transparent)",
    ),
    ("surfaces.panel.geometry.width", "520px"),
    ("shape.radius-lg", "26px"),
    (
        "modules.separator.background.color",
        "{palette.border.default}",
    ),
    ("modules.separator.border.color", "{palette.primary.300}"),
    ("modules.separator.shadow.blur", "0px"),
    ("modules.separator.width", "4px"),
    ("bar.modules.tray.gap", "8px"),
    ("bar.modules.tray.size", "18px"),
    (
        "dock.modules.applications.indicators.counter.background-color",
        "{palette.primary.500}",
    ),
    (
        "dock.modules.applications.indicators.counter.edge-offset",
        "-28px",
    ),
    ("dock.modules.applications.indicators.counter.radius", "0px"),
    (
        "dock.modules.applications.indicators.counter.shadow.blur",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.counter.along-edge-offset",
        "20px",
    ),
    (
        "dock.modules.applications.indicators.counter.dot.gap",
        "4px",
    ),
    ("dock.modules.applications.indicators.edge-offset", "0px"),
    (
        "dock.modules.applications.indicators.focus.edge-offset",
        "4px",
    ),
    ("dock.modules.applications.indicators.focus.height", "5px"),
    ("dock.modules.applications.indicators.focus.radius", "4px"),
    ("bar.app-icons.brightness", "36"),
    ("bar.app-icons.enabled", "1"),
    ("bar.app-icons.saturation", "132"),
    ("bar.background.material", "acrylic"),
    ("icons.pack", "fluent"),
    ("modules.tray.chip.enabled", "1"),
    ("palette.feedback.danger", "#c84a47"),
    ("palette.feedback.info", "#0082c0"),
    ("palette.feedback.ok", "#009342"),
    ("palette.feedback.warn", "#9a7300"),
    ("palette.primary.200", "#c6aeef"),
    ("palette.primary.300", "#a97fe6"),
    ("palette.primary.400", "#9356dc"),
    ("palette.primary.500", "#7f30cd"),
    ("palette.primary.600", "#6a20af"),
    ("palette.primary.700", "#53158a"),
    ("shell.background.material", "thin"),
    // The border of the Bar, its own since it follows the Theme's otherwise (format 23).
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.bottom", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.bottom", "2px"),
    ("bar.frame.border.width.left", "0px"),
];

// Daylight: the light Theme,
// as the owner chose it on 2026-10-26, then its v2 of 2026-10-28,
// tuned by the owner in the dev run and taken over from the owner's profile as is, again on 2026-11-04.
// The alpha of a tint lives in its colour. The Bar is bare (no material, 3 % of the primary) with
// a white ink for its text, glyphs, Brand and System menu: the wallpaper itself, as a menu bar in light
// mode, which needs a wallpaper whose top is mid-tone or darker (it does not follow what is under
// it yet). The
// palette's text is white too; Settings keeps its own text readable (4.5:1 on each of its grounds). The
// primary scale is a pale coral, the feedback colours lighter. The shared material is Thin, for the Dock
// and the Surfaces. The Dock is a milky glass held by a faint rim, its items on a warm ground. Surfaces
// are the Dock's milky glass too (owner, 2026-11-10: a real tint), at 25 %, the most that keeps
// the white ink at 4.5:1 and the Timer ring at 3:1 over a dark desktop; they wear a white hairline,
// not gloof's orchid border: a Theme with an identity of its own (owner, 2026-10-27).
const DAYLIGHT_THEME_OVERRIDES: &[(&str, &str)] = &[
    ("palette.border.default", "#cfc8bd"),
    ("palette.border.subtle", "#e4dfd7"),
    ("palette.feedback.attention", "{palette.primary.400}"),
    ("palette.feedback.danger", "#f19e97"),
    ("palette.feedback.info", "#79c0f1"),
    ("palette.feedback.ok", "#88ca95"),
    ("palette.feedback.warn", "#d5b36a"),
    ("palette.plane.bg", "#f4f1ec"),
    ("palette.plane.overlay", "#ece8e1e8"),
    ("palette.plane.raised", "#ffffff26"),
    ("palette.plane.surface", "#fbfaf729"),
    ("palette.primary.200", "#ece7e1"),
    ("palette.primary.300", "#e1dad1"),
    ("palette.primary.400", "#d9cfc3"),
    ("palette.primary.500", "#d1c6b9"),
    ("palette.primary.600", "#aea498"),
    ("palette.primary.700", "#898178"),
    ("palette.semantic.elevated", "rgba(0, 0, 0, .045)"),
    ("palette.semantic.elevated-hover", "rgba(0, 0, 0, .08)"),
    ("palette.semantic.on-notification", "{palette.text.strong}"),
    ("palette.text.default", "#fffffff0"),
    ("palette.text.muted", "#ffffffc4"),
    ("palette.text.strong", "#ffffff"),
    ("material.border.opacity", "0.23"),
    ("material.grain.opacity", "0"),
    ("material.opacity", "0.04"),
    ("material.shadow-opacity", "0.12"),
    ("shape.radius", "10px"),
    ("shape.radius-lg", "22px"),
    ("shape.radius-pill", "100px"),
    ("shape.radius-sm", "6px"),
    ("shell.background.blur-radius", "5px"),
    ("shell.background.grain.size", "88px"),
    ("shell.background.material", "thin"),
    (
        "bar.background.color",
        "color-mix(in srgb, {palette.primary.500} 3%, transparent)",
    ),
    ("bar.background.material", "off"),
    ("bar.composed.accent", "#ffffff"),
    ("bar.composed.muted-text", "rgba(255, 255, 255, .72)"),
    ("bar.composed.text", "#ffffff"),
    (
        "bar.frame.border.color.bottom",
        "color-mix(in srgb, {palette.text.strong} 8%, transparent)",
    ),
    ("bar.frame.border.width.bottom", "0px"),
    ("bar.layout.gap", "18px"),
    ("bar.app-icons.enabled", "1"),
    ("bar.app-icons.grayscale", "100"),
    ("bar.modules.tray.gap", "10px"),
    (
        "dock.background.color",
        "color-mix(in srgb, {palette.plane.bg} 59%, transparent)",
    ),
    ("dock.frame.margin.bottom", "4px"),
    ("dock.frame.padding.bottom", "6px"),
    ("dock.frame.padding.left", "8px"),
    ("dock.frame.padding.right", "8px"),
    ("dock.frame.padding.top", "6px"),
    ("dock.items.background.color", "#ede0d3de"),
    ("dock.items.gap", "6px"),
    ("dock.items.icon-size", "35px"),
    ("dock.items.padding", "4px"),
    ("dock.items.shadow.blur", "2px"),
    (
        "dock.items.shadow.color",
        "color-mix(in srgb, {palette.border.default} 54%, transparent)",
    ),
    (
        "dock.modules.applications.indicators.counter.dot.gap",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.counter.edge-offset",
        "-38px",
    ),
    (
        "dock.modules.applications.indicators.counter.padding",
        "3px",
    ),
    (
        "dock.modules.applications.indicators.counter.radius",
        "{shape.radius}",
    ),
    ("dock.modules.applications.indicators.edge-offset", "0px"),
    (
        "dock.modules.applications.indicators.focus.color",
        "{palette.primary.700}",
    ),
    (
        "dock.modules.applications.indicators.focus.edge-offset",
        "4px",
    ),
    ("dock.modules.applications.indicators.focus.height", "5px"),
    (
        "dock.modules.applications.indicators.focus.radius",
        "{shape.radius-sm}",
    ),
    ("dock.modules.applications.indicators.focus.width", "20px"),
    (
        "dock.modules.applications.indicators.open-window.color",
        "{palette.primary.500}",
    ),
    (
        "dock.modules.applications.indicators.open-window.edge-offset",
        "3px",
    ),
    (
        "dock.modules.applications.indicators.open-window.radius",
        "{shape.radius-sm}",
    ),
    (
        "dock.modules.applications.indicators.open-window.shadow.blur",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.open-window.shadow.color",
        "color-mix(in srgb, {palette.primary.500} 0%, transparent)",
    ),
    (
        "dock.modules.applications.indicators.open-window.width",
        "10px",
    ),
    ("modules.common.chip.radius", "{shape.radius}"),
    // The chips follow the Bar's text color; Daylight's Bar text (#ffffff) is not its
    // palette text (#fffffff0), so the chips keep the color they had.
    ("modules.common.chip.text.color", "{palette.text.default}"),
    // The neutral indicator palette leaves the default track (text at 50 %) under 3:1 on a dark
    // desktop; 65 % keeps it readable on both grounds.
    (
        "modules.datetime.flyout.ring.background.color",
        "color-mix(in srgb, {palette.semantic.text} 65%, transparent)",
    ),
    ("modules.separator.border.width", "0px"),
    ("modules.separator.height", "28px"),
    ("surfaces.common.frame.radius", "{shape.radius}"),
    ("surfaces.panel.geometry.anchor-gap", "8px"),
    ("icons.pack", "lucide"),
    ("modules.applications.icons.idle-opacity", "0.61"),
    (
        "shell.background.color",
        "color-mix(in srgb, {palette.primary.500} 42%, transparent)",
    ),
    ("shell.background.veil.color", "{palette.primary.400}"),
    // Effects: each Theme its own motion (owner's decision of 6 Dec).
    ("effects.dock-app-response.attention", "breathe"),
    ("effects.dock-app-response.launch", "rise"),
    ("effects.dock-organic-motion.magnification-scale", "1.5"),
    ("effects.surface-motion.zoom-from", "0.96"),
    // The border of the Bar, its own since it follows the Theme's otherwise (format 23).
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.left", "0px"),
];

// Nord composition validated in the daily instance on 2026-08-27, taken over from its
// active profile on 2026-10-15 (Dock indicators, Flyout gap). It stays additive: an existing
// local profile is never replaced and Restore original preset is the only gesture that reapplies
// this canonical reference.
const NORD_THEME_OVERRIDES: &[(&str, &str)] = &[
    (
        "bar.background.color",
        "color-mix(in srgb, {palette.plane.bg} calc({material.opacity} * 100%), transparent)",
    ),
    (
        "modules.common.chip.background.color",
        "color-mix(in srgb, {palette.border.default} 82%, transparent)",
    ),
    (
        "modules.common.chip.border.color",
        "{palette.plane.surface}",
    ),
    ("modules.common.chip.border.width", "0px"),
    ("modules.common.chip.enabled", "1"),
    ("modules.common.chip.padding.left", "8px"),
    ("modules.common.chip.padding.right", "8px"),
    ("modules.common.chip.radius", "{shape.radius}"),
    ("modules.common.chip.shadow.blur", "2px"),
    (
        "modules.common.chip.shadow.color",
        "color-mix(in srgb, {palette.primary.500} calc({material.shadow-opacity} * 100%), transparent)",
    ),
    ("modules.common.chip.shadow.y", "0px"),
    ("modules.common.chip.text.color", "{palette.plane.bg}"),
    ("bar.frame.border.width.bottom", "0px"),
    ("bar.frame.padding.left", "8px"),
    ("bar.frame.padding.right", "8px"),
    ("bar.layout.gap", "8px"),
    ("bar.app-icons.brightness", "135"),
    ("bar.app-icons.contrast", "80"),
    ("bar.app-icons.enabled", "1"),
    ("bar.app-icons.saturation", "50"),
    ("bar.app-icons.tint", "80"),
    ("bar.app-icons.tint-color", "#eceff4"),
    (
        "dock.background.color",
        "color-mix(in srgb, {palette.plane.overlay} calc({material.opacity} * 100%), transparent)",
    ),
    ("dock.frame.margin.bottom", "2px"),
    ("dock.frame.padding.bottom", "6px"),
    ("dock.frame.padding.left", "40px"),
    ("dock.frame.padding.right", "40px"),
    ("dock.frame.padding.top", "6px"),
    ("dock.frame.radius.bottom-left", "{shape.radius}"),
    ("dock.frame.radius.bottom-right", "{shape.radius}"),
    ("dock.frame.radius.top-left", "{shape.radius}"),
    ("dock.frame.radius.top-right", "{shape.radius}"),
    ("dock.items.icon-size", "28px"),
    ("dock.app-icons.brightness", "120"),
    ("dock.app-icons.contrast", "70"),
    ("dock.app-icons.enabled", "1"),
    ("dock.app-icons.saturation", "60"),
    ("dock.app-icons.tint", "50"),
    (
        "dock.modules.applications.indicators.counter.along-edge-offset",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.counter.background-color",
        "{palette.primary.700}",
    ),
    (
        "dock.modules.applications.indicators.counter.dot.color",
        "{palette.feedback.info}",
    ),
    (
        "dock.modules.applications.indicators.counter.edge-offset",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.counter.number-size",
        "12px",
    ),
    (
        "dock.modules.applications.indicators.counter.padding",
        "1px",
    ),
    (
        "dock.modules.applications.indicators.counter.radius",
        "{shape.radius-sm}",
    ),
    (
        "dock.modules.applications.indicators.counter.shadow.blur",
        "2px",
    ),
    (
        "dock.modules.applications.indicators.counter.shadow.color",
        "color-mix(in srgb, {palette.primary.200} calc({material.shadow-opacity} * 100%), transparent)",
    ),
    (
        "dock.modules.applications.indicators.counter.text-color",
        "{palette.text.default}",
    ),
    ("dock.modules.applications.indicators.edge-offset", "0px"),
    (
        "dock.modules.applications.indicators.focus.color",
        "{palette.text.default}",
    ),
    (
        "dock.modules.applications.indicators.focus.edge-offset",
        "4px",
    ),
    ("dock.modules.applications.indicators.focus.radius", "2px"),
    (
        "dock.modules.applications.indicators.focus.shadow.color",
        "color-mix(in srgb, {palette.primary.200} calc({material.shadow-opacity} * 100%), transparent)",
    ),
    ("dock.modules.applications.indicators.focus.width", "18px"),
    (
        "dock.modules.applications.indicators.open-window.edge-offset",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.open-window.radius",
        "2px",
    ),
    (
        "dock.modules.applications.indicators.open-window.shadow.blur",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.open-window.shadow.color",
        "color-mix(in srgb, {palette.primary.500} calc({material.shadow-opacity} * 100%), transparent)",
    ),
    (
        "dock.modules.applications.indicators.open-window.width",
        "16px",
    ),
    ("material.blur", "16px"),
    ("material.border.opacity", "1"),
    ("material.opacity", "1"),
    ("material.shadow-opacity", "0.6"),
    ("modules.separator.border.color", "{palette.border.default}"),
    ("modules.separator.radius", "{shape.radius-sm}"),
    ("modules.separator.width", "2px"),
    ("palette.border.default", "#616e88"),
    ("palette.border.subtle", "#4c566a"),
    ("palette.feedback.danger", "#bf616a"),
    ("palette.feedback.info", "#81a1c1"),
    ("palette.feedback.ok", "#a3be8c"),
    ("palette.feedback.warn", "#ebcb8b"),
    ("palette.plane.bg", "#2e3440"),
    ("palette.plane.overlay", "#434c5e"),
    ("palette.plane.raised", "#3b4252"),
    ("palette.plane.surface", "#343b49"),
    ("palette.primary.200", "#8fbcbb"),
    ("palette.primary.300", "#88c0d0"),
    ("palette.primary.400", "#81a1c1"),
    ("palette.primary.500", "#5e81ac"),
    ("palette.primary.600", "#527398"),
    ("palette.primary.700", "#465f7d"),
    ("palette.text.default", "#d8dee9"),
    ("palette.text.muted", "#aab3c5"),
    ("palette.text.strong", "#eceff4"),
    ("shape.radius-lg", "16px"),
    ("shape.radius-sm", "4px"),
    ("surfaces.flyout.frame.radius", "{shape.radius}"),
    ("surfaces.flyout.geometry.anchor-gap", "14px"),
    ("surfaces.flyout.geometry.max-width", "510px"),
    // Effects: each Theme its own motion (owner's decision of 6 Dec).
    ("effects.dock-app-response.launch", "pulse"),
    ("effects.dock-app-response.unpin", "fade"),
    ("effects.dock-organic-motion.magnification-scale", "1.6"),
    ("effects.surface-motion.enter-duration", "150"),
    ("effects.surface-motion.exit-duration", "110"),
    // The border of the Bar, its own since it follows the Theme's otherwise (format 23).
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.bottom", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.left", "0px"),
];

// Compositions validated in the local profiles on 2026-09-03. Like Nord, they stay additive:
// they feed new installations and Restore original preset without ever replacing an existing
// user profile.
const EVERFOREST_THEME_OVERRIDES: &[(&str, &str)] = &[
    ("bar.app-icons.enabled", "1"),
    ("bar.app-icons.grayscale", "100"),
    ("bar.app-icons.saturation", "67"),
    ("bar.app-icons.tint", "39"),
    ("bar.frame.border.width.bottom", "0px"),
    (
        "modules.common.chip.background.color",
        "color-mix(in srgb, {palette.plane.raised} 0%, transparent)",
    ),
    (
        "modules.common.chip.border.color",
        "color-mix(in srgb, {palette.border.subtle} 0%, transparent)",
    ),
    ("modules.common.chip.border.width", "0px"),
    ("modules.common.chip.shadow.blur", "0px"),
    ("modules.common.chip.shadow.color", "#00000000"),
    ("palette.plane.bg", "#232a2e"),
    ("material.blur", "10px"),
    ("palette.border.default", "{palette.primary.700}"),
    ("palette.border.subtle", "#475258"),
    ("palette.feedback.danger", "#e67e80"),
    ("dock.app-icons.enabled", "1"),
    ("dock.app-icons.grayscale", "35"),
    ("dock.app-icons.saturation", "41"),
    (
        "dock.frame.border.color",
        "color-mix(in srgb, {palette.border.default} 15%, transparent)",
    ),
    ("dock.frame.margin.bottom", "5px"),
    ("dock.frame.radius.bottom-left", "{shape.radius}"),
    ("dock.frame.radius.bottom-right", "{shape.radius}"),
    ("dock.frame.radius.top-left", "{shape.radius}"),
    ("dock.frame.radius.top-right", "{shape.radius}"),
    ("dock.items.gap", "20px"),
    ("dock.items.padding", "2px"),
    ("dock.frame.padding.bottom", "10px"),
    ("dock.frame.padding.left", "20px"),
    ("dock.frame.padding.right", "20px"),
    ("dock.frame.padding.top", "10px"),
    ("surfaces.flyout.geometry.anchor-gap", "6px"),
    (
        "surfaces.flyout.items.background.color",
        "color-mix(in srgb, {palette.plane.bg} 85%, transparent)",
    ),
    ("surfaces.flyout.geometry.max-width", "480px"),
    (
        "dock.modules.applications.indicators.focus.color",
        "{palette.primary.300}",
    ),
    (
        "dock.modules.applications.indicators.focus.shadow.blur",
        "10px",
    ),
    ("dock.modules.applications.indicators.focus.width", "8px"),
    ("bar.layout.gap", "20px"),
    ("dock.items.icon-size", "30px"),
    ("palette.feedback.info", "#7fbbb3"),
    ("material.border.opacity", "0.1"),
    ("material.border.width", "2px"),
    ("material.opacity", "0.5"),
    ("material.shadow-opacity", "0.5"),
    ("palette.feedback.ok", "#a7c080"),
    (
        "dock.modules.applications.indicators.open-window.color",
        "{palette.plane.surface}",
    ),
    (
        "dock.modules.applications.indicators.open-window.height",
        "5px",
    ),
    (
        "dock.modules.applications.indicators.open-window.edge-offset",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.open-window.radius",
        "{shape.radius-sm}",
    ),
    (
        "dock.modules.applications.indicators.open-window.width",
        "5px",
    ),
    ("palette.plane.overlay", "#3d484d"),
    (
        "surfaces.panel.items.background.color",
        "color-mix(in srgb, {palette.plane.bg} 85%, transparent)",
    ),
    ("palette.primary.200", "#dce6c4"),
    ("palette.primary.300", "#c5d6a4"),
    ("palette.primary.400", "#b4ca91"),
    ("palette.primary.500", "#a7c080"),
    ("palette.primary.600", "#859a68"),
    ("palette.primary.700", "#657850"),
    ("shape.radius", "10px"),
    ("palette.plane.raised", "#343f44"),
    ("shell.background.blur-radius", "3.75px"),
    (
        "shell.background.color",
        "color-mix(in srgb, {palette.border.default} 10%, transparent)",
    ),
    ("shell.background.grain.size", "120px"),
    ("shell.background.material", "blur"),
    ("palette.plane.surface", "#2d353b"),
    ("palette.text.default", "#d3c6aa"),
    ("palette.text.muted", "#859289"),
    ("palette.text.strong", "#e6dfc7"),
    ("palette.feedback.warn", "#dbbc7f"),
    (
        "dock.modules.applications.indicators.counter.background-color",
        "{palette.plane.surface}",
    ),
    (
        "dock.modules.applications.indicators.counter.text-color",
        "{palette.primary.500}",
    ),
    (
        "dock.modules.applications.indicators.counter.number-size",
        "12px",
    ),
    (
        "dock.modules.applications.indicators.counter.edge-offset",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.counter.padding",
        "2px",
    ),
    (
        "dock.modules.applications.indicators.counter.radius",
        "{shape.radius-sm}",
    ),
    (
        "dock.modules.applications.indicators.counter.shadow.blur",
        "{material.blur}",
    ),
    (
        "dock.modules.applications.indicators.counter.shadow.color",
        "color-mix(in srgb, {palette.primary.500} calc({material.shadow-opacity} * 100%), transparent)",
    ),
    (
        "dock.modules.applications.indicators.counter.along-edge-offset",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.focus.edge-offset",
        "4px",
    ),
    ("dock.modules.applications.indicators.focus.height", "8px"),
    (
        "dock.modules.applications.indicators.focus.radius",
        "{shape.radius-sm}",
    ),
    // Effects: each Theme its own motion (owner's decision of 6 Dec).
    ("effects.dock-app-response.duration", "750"),
    ("effects.dock-app-response.launch", "rise"),
    ("effects.dock-organic-motion.influence", "140px"),
    ("effects.dock-organic-motion.magnification-scale", "1.7"),
    ("effects.surface-motion.enter-duration", "220"),
    ("effects.surface-motion.exit-duration", "170"),
    // The border of the Bar, its own since it follows the Theme's otherwise (format 23).
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.bottom", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.left", "0px"),
];

const WINDOWS_11_DARK_THEME_OVERRIDES: &[(&str, &str)] = &[
    ("bar.frame.border.width.bottom", "0px"),
    ("bar.background.grain.opacity", "0.1"),
    ("bar.background.grain.size", "104px"),
    ("bar.frame.padding.left", "10px"),
    ("bar.frame.padding.right", "10px"),
    ("palette.plane.bg", "#171717"),
    ("palette.border.default", "#525252"),
    ("palette.border.subtle", "#3a3a3a"),
    ("palette.feedback.danger", "#ff99a4"),
    (
        "dock.frame.border.color",
        "color-mix(in srgb, {palette.border.default} calc({material.border.opacity} * 100%), transparent)",
    ),
    ("dock.frame.margin.bottom", "6px"),
    ("dock.frame.radius.bottom-left", "{shape.radius-sm}"),
    ("dock.frame.radius.bottom-right", "{shape.radius-sm}"),
    ("dock.frame.radius.top-left", "{shape.radius-sm}"),
    ("dock.frame.radius.top-right", "{shape.radius-sm}"),
    ("dock.frame.padding.bottom", "6px"),
    ("dock.frame.padding.top", "6px"),
    ("dock.modules.tray.gap", "4px"),
    ("dock.modules.tray.icon-size", "18px"),
    ("dock.modules.tray.size", "26px"),
    ("surfaces.flyout.geometry.anchor-gap", "12px"),
    ("surfaces.flyout.background.blur-radius", "0px"),
    (
        "surfaces.flyout.items.background.color",
        "color-mix(in srgb, {palette.plane.raised} 0%, transparent)",
    ),
    ("dock.modules.applications.indicators.focus.width", "20px"),
    ("bar.layout.gap", "15px"),
    ("dock.items.icon-size", "36px"),
    ("palette.feedback.info", "#60cdff"),
    ("palette.feedback.ok", "#6ccb5f"),
    ("palette.plane.overlay", "#2d2d2d"),
    (
        "surfaces.overlay.background.color",
        "rgba(32, 32, 32, 0.86)",
    ),
    ("surfaces.common.background.blur-radius", "4px"),
    ("surfaces.common.background.color", "#20202000"),
    ("surfaces.common.background.grain.opacity", "0.18"),
    ("surfaces.common.background.grain.size", "96px"),
    ("surfaces.common.background.material", "acrylic"),
    ("palette.primary.200", "#b3e5ff"),
    ("palette.primary.300", "#8fd8ff"),
    ("palette.primary.400", "#6dceff"),
    ("palette.primary.500", "#60cdff"),
    ("palette.primary.600", "#3aa0d8"),
    ("palette.primary.700", "#0067c0"),
    ("palette.plane.raised", "#272727"),
    ("modules.separator.border.color", "{palette.primary.500}"),
    ("shell.background.blur-radius", "9px"),
    (
        "shell.background.color",
        "color-mix(in srgb, {palette.plane.surface} 5%, transparent)",
    ),
    ("shell.background.grain.opacity", "0.01"),
    ("shell.background.grain.size", "32px"),
    ("shell.background.material", "blur"),
    ("palette.plane.surface", "#202020"),
    ("palette.text.default", "#d6d6d6"),
    ("palette.text.muted", "#a6a6a6"),
    ("palette.text.strong", "#ffffff"),
    ("palette.feedback.warn", "#fce100"),
    (
        "dock.modules.applications.indicators.counter.edge-offset",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.counter.along-edge-offset",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.focus.edge-offset",
        "4px",
    ),
    // Effects: each Theme its own motion (owner's decision of 6 Dec).
    ("effects.dock-organic-motion.magnification", "none"),
    ("effects.surface-motion.origin", "trigger"),
    ("effects.surface-motion.slide", "1"),
    ("effects.surface-motion.slide-distance", "16px"),
    ("effects.surface-motion.zoom", "0"),
    // The border of the Bar, its own since it follows the Theme's otherwise (format 23).
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.bottom", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.left", "0px"),
];

/// The owner's Vivid Neon profile of 2026-12-30: a Dark 11 with a purple accent, the
/// Vivid Glass of the lens, Neon contours and a flickering Chromatic motion.
const VIVID_NEON_THEME_OVERRIDES: &[(&str, &str)] = &[
    ("bar.frame.border.width.bottom", "0px"),
    ("bar.frame.padding.left", "10px"),
    ("bar.frame.padding.right", "10px"),
    ("bar.layout.gap", "20px"),
    (
        "dock.frame.border.color",
        "color-mix(in srgb, #a84b4b calc({material.border.opacity} * 100%), transparent)",
    ),
    ("dock.frame.margin.bottom", "6px"),
    ("dock.frame.padding.bottom", "6px"),
    ("dock.frame.padding.top", "6px"),
    ("dock.items.icon-size", "26px"),
    (
        "dock.modules.applications.indicators.counter.along-edge-offset",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.counter.edge-offset",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.focus.edge-offset",
        "4px",
    ),
    ("dock.modules.applications.indicators.focus.width", "20px"),
    ("dock.modules.tray.gap", "4px"),
    ("dock.modules.tray.icon-size", "18px"),
    ("dock.modules.tray.size", "26px"),
    ("modules.separator.border.color", "{palette.primary.500}"),
    ("palette.border.default", "#525252"),
    ("palette.border.subtle", "#3a3a3a"),
    ("palette.feedback.danger", "#b85a54"),
    ("palette.feedback.info", "#1e82bb"),
    ("palette.feedback.ok", "#3b8e52"),
    ("palette.feedback.warn", "#9a7300"),
    ("palette.plane.bg", "#171717"),
    ("palette.plane.overlay", "#2d2d2d"),
    ("palette.plane.raised", "#272727"),
    ("palette.plane.surface", "#202020"),
    ("palette.primary.200", "#b59ac7"),
    ("palette.primary.300", "#8f63aa"),
    ("palette.primary.400", "#703590"),
    ("palette.primary.500", "#550377"),
    ("palette.primary.600", "#460063"),
    ("palette.primary.700", "#35004c"),
    ("palette.text.default", "#d6d6d6"),
    ("palette.text.muted", "#a6a6a6"),
    ("palette.text.strong", "#ffffff"),
    ("shell.background.blur-radius", "0px"),
    (
        "shell.background.color",
        "color-mix(in srgb, {palette.plane.surface} 16%, transparent)",
    ),
    ("shell.background.custom-glass.curve", "0.11"),
    ("shell.background.custom-glass.dark-edge", "0.33"),
    ("shell.background.custom-glass.depth", "10.5px"),
    ("shell.background.custom-glass.dispersion", "0.53"),
    ("shell.background.custom-glass.inner-shade", "0.26"),
    ("shell.background.custom-glass.light-floor", "0.05"),
    ("shell.background.custom-glass.light-spill", "0.81"),
    ("shell.background.custom-glass.magnify", "1.11"),
    ("shell.background.custom-glass.outer-ring", "5.5px"),
    ("shell.background.custom-glass.preset", "vivid-glass"),
    ("shell.background.custom-glass.refraction", "18.5"),
    ("shell.background.custom-glass.rim", "0.09"),
    ("shell.background.custom-glass.rim-width", "2px"),
    ("shell.background.custom-glass.saturation", "1.18"),
    ("shell.background.grain.opacity", "0"),
    ("shell.background.grain.size", "8px"),
    ("shell.background.material", "custom-glass"),
    ("shell.chromatic-motion.amount", "3px"),
    ("shell.chromatic-motion.enabled", "1"),
    ("shell.chromatic-motion.fluidity", "21"),
    ("shell.chromatic-motion.frequency", "0.2"),
    ("shell.chromatic-motion.image-preservation", "56"),
    ("shell.chromatic-motion.mix", "67"),
    ("shell.chromatic-motion.pattern", "flicker"),
    ("shell.chromatic-motion.primary", "#ffe014"),
    ("shell.chromatic-motion.scale", "58"),
    ("shell.chromatic-motion.secondary", "#611176"),
    ("shell.chromatic-motion.speed", "1"),
    ("shell.chromatic-motion.target", "neon"),
    ("shell.neon.enabled", "1"),
    ("shell.neon.primary", "#00ffe7"),
    ("shell.neon.secondary", "#f100ff"),
    ("shell.neon.separation", "5.5px"),
    // No `surfaces.common.background.color` of its own: the popups take the Bar's background
    // (`shell.background.color`, 55 %) and show their glass at rest. At 90 % it hid the glass
    // as soon as the liquid settled.
    (
        "surfaces.common.items.background.color",
        "color-mix(in srgb, {palette.plane.raised} 41%, transparent)",
    ),
    ("surfaces.flyout.geometry.anchor-gap", "12px"),
    ("shell.background.custom-glass.content-depth", "0"),
    ("shell.background.custom-glass.content-tone", "0.77"),
    ("surfaces.common.background.blur-radius", "27.25px"),
    // Effects: each Theme its own motion (owner's decision of 6 Dec).
    // A bare reference: the Effect reads it as the Neon's own CSS name (`parameter_from_theme`);
    // inside a `var()` it would stay unresolved text.
    ("effects.dock-app-response.color", "{shell.neon.primary}"),
    ("effects.dock-app-response.ungroup", "zap"),
    ("effects.dock-app-response.unpin", "zap"),
    ("effects.liquid.amount", "1.15"),
    ("effects.liquid.enabled", "1"),
    ("effects.liquid.flyout", "1"),
    ("effects.dock-app-response.duration", "300"),
    ("effects.dock-app-response.focus", "lift"),
    ("effects.dock-app-response.follow-arrival-impact", "0.01"),
    ("effects.dock-app-response.follow-duration-ms", "500"),
    (
        "effects.dock-app-response.follow-hide-open-indicator-at-percent",
        "90",
    ),
    ("effects.dock-app-response.follow-inertia", "0.61"),
    (
        "effects.dock-app-response.follow-minimum-arrival-scale",
        "0.5",
    ),
    ("effects.dock-app-response.follow-stretch-force", "0.01"),
    ("effects.dock-app-response.follow-stretch-limit", "5"),
    ("effects.dock-app-response.intensity", "1.8"),
    ("effects.dock-app-response.spread", "15px"),
    ("effects.dock-organic-motion.edge-margin", "15px"),
    ("effects.dock-organic-motion.edge-smoothness", "1.8"),
    ("effects.dock-organic-motion.influence", "160px"),
    ("effects.dock-organic-motion.magnification-scale", "2.15"),
    (
        "effects.dock-organic-motion.neighbor-pop-duration-ms",
        "320",
    ),
    ("effects.dock-organic-motion.pickup-scale", "1.6"),
    ("effects.dock-organic-motion.relax-duration-ms", "70"),
    ("effects.dock-organic-motion.rise", "25px"),
    ("effects.dock-organic-motion.spring", "0.1"),
    ("effects.dock-organic-motion.tilt", "1.5"),
    ("effects.dock-organic-motion.tilt-limit", "40"),
    ("effects.liquid.bar", "1"),
    ("effects.liquid.damping", "3"),
    ("effects.liquid.highlights", "0.5"),
    ("effects.liquid.overlay", "1"),
    ("effects.liquid.panel", "1"),
    ("effects.liquid.stiffness", "20"),
    ("effects.liquid.wake-strength", "1.35"),
    ("effects.liquid.wake-width", "1.3"),
    ("effects.liquid.wave-speed", "500"),
    ("effects.surface-motion.enter-duration", "300"),
    ("effects.surface-motion.exit-bounce", "1"),
    ("effects.surface-motion.exit-bounce-end", "0.26"),
    ("effects.surface-motion.exit-bounce-overshoot", "9.5"),
    ("effects.surface-motion.exit-bounce-start", "0"),
    ("effects.surface-motion.exit-duration", "920"),
    ("effects.surface-motion.exit-fade", "0"),
    ("effects.surface-motion.exit-fade-curve-x1", "0.8"),
    ("effects.surface-motion.exit-fade-curve-x2", "0.8"),
    ("effects.surface-motion.exit-fade-curve-y1", "0"),
    ("effects.surface-motion.exit-fade-curve-y2", "0.2"),
    ("effects.surface-motion.exit-folds-count", "3"),
    ("effects.surface-motion.exit-folds-curve-x1", "0.75"),
    ("effects.surface-motion.exit-folds-curve-x2", "0.75"),
    ("effects.surface-motion.exit-folds-curve-y1", "0"),
    ("effects.surface-motion.exit-folds-curve-y2", "0.9"),
    ("effects.surface-motion.exit-folds-depth", "0.8"),
    ("effects.surface-motion.exit-funnel-bend-end", "0.25"),
    ("effects.surface-motion.exit-funnel-curve-x1", "0.75"),
    ("effects.surface-motion.exit-funnel-curve-x2", "0.75"),
    ("effects.surface-motion.exit-funnel-curve-y1", "0"),
    ("effects.surface-motion.exit-funnel-curve-y2", "0.9"),
    ("effects.surface-motion.exit-funnel-neck", "0"),
    ("effects.surface-motion.exit-funnel-sides-x1", "0.55"),
    ("effects.surface-motion.exit-funnel-sides-x2", "0.68"),
    ("effects.surface-motion.exit-funnel-sides-y1", "0.06"),
    ("effects.surface-motion.exit-funnel-sides-y2", "0.19"),
    ("effects.surface-motion.exit-funnel-slide-start", "0.25"),
    ("effects.surface-motion.exit-rotation-angle", "0"),
    ("effects.surface-motion.exit-rotation-curve-x1", "0.42"),
    ("effects.surface-motion.exit-rotation-curve-x2", "1"),
    ("effects.surface-motion.exit-rotation-curve-y1", "0"),
    ("effects.surface-motion.exit-rotation-turns", "2"),
    ("effects.surface-motion.exit-slide", "1"),
    ("effects.surface-motion.exit-slide-curve-x1", "0.36"),
    ("effects.surface-motion.exit-slide-curve-x2", "0.77"),
    ("effects.surface-motion.exit-slide-curve-y1", "-1"),
    ("effects.surface-motion.exit-slide-curve-y2", "2"),
    ("effects.surface-motion.exit-slide-distance", "0px"),
    ("effects.surface-motion.exit-slide-start", "0.25"),
    ("effects.surface-motion.exit-tilt", "1"),
    ("effects.surface-motion.exit-tilt-curve-x1", "0.8"),
    ("effects.surface-motion.exit-tilt-curve-x2", "0.8"),
    ("effects.surface-motion.exit-tilt-curve-y1", "0"),
    ("effects.surface-motion.exit-tilt-curve-y2", "0.2"),
    ("effects.surface-motion.exit-tilt-x", "-60"),
    ("effects.surface-motion.exit-waves-amplitude", "60px"),
    ("effects.surface-motion.exit-waves-count", "6"),
    ("effects.surface-motion.exit-waves-speed", "4"),
    ("effects.surface-motion.exit-waves-start", "0.56"),
    ("effects.surface-motion.exit-zoom-curve-x1", "0.8"),
    ("effects.surface-motion.exit-zoom-curve-x2", "1"),
    ("effects.surface-motion.exit-zoom-curve-y1", "0"),
    ("effects.surface-motion.exit-zoom-curve-y2", "-0.04"),
    ("effects.surface-motion.exit-zoom-from", "0.34"),
    ("effects.surface-motion.fade", "0"),
    ("effects.surface-motion.folds-curve-x1", "0.25"),
    ("effects.surface-motion.folds-curve-x2", "0.25"),
    ("effects.surface-motion.folds-curve-y1", "0.1"),
    ("effects.surface-motion.funnel", "1"),
    ("effects.surface-motion.funnel-bend-end", "0.25"),
    ("effects.surface-motion.funnel-curve-x1", "0.25"),
    ("effects.surface-motion.funnel-curve-x2", "0.25"),
    ("effects.surface-motion.funnel-curve-y1", "0.1"),
    ("effects.surface-motion.funnel-neck", "0"),
    ("effects.surface-motion.funnel-sides-x1", "0.55"),
    ("effects.surface-motion.funnel-sides-x2", "0.68"),
    ("effects.surface-motion.funnel-sides-y1", "0.06"),
    ("effects.surface-motion.funnel-sides-y2", "0.19"),
    ("effects.surface-motion.funnel-slide-start", "0.25"),
    ("effects.surface-motion.origin", "trigger"),
    ("effects.surface-motion.rotation-angle", "0"),
    ("effects.surface-motion.rotation-curve-x1", "0"),
    ("effects.surface-motion.rotation-curve-x2", "0.58"),
    ("effects.surface-motion.rotation-curve-y1", "0"),
    ("effects.surface-motion.rotation-turns", "2"),
    ("effects.surface-motion.slide-curve-x1", "0.25"),
    ("effects.surface-motion.slide-curve-x2", "0.25"),
    ("effects.surface-motion.slide-curve-y1", "0.1"),
    ("effects.surface-motion.slide-distance", "24px"),
    ("effects.surface-motion.slide-end", "0.6"),
    ("effects.surface-motion.tilt-x", "-60"),
    ("effects.surface-motion.waves-amplitude", "14px"),
    ("effects.surface-motion.zoom", "0"),
    ("effects.surface-motion.zoom-from", "0.85"),
    ("effects.systray-drag.drop-arc", "10px"),
    ("effects.systray-drag.drop-duration-ms", "250"),
    ("effects.systray-drag.ghost-background", "#2d2d2d00"),
    ("effects.systray-drag.ghost-radius", "{shape.radius-sm}"),
    (
        "effects.systray-drag.indicator-color",
        "{palette.primary.700}",
    ),
    ("effects.systray-drag.indicator-glow", "5px"),
    ("effects.systray-drag.insertion-duration-ms", "200"),
    ("effects.systray-drag.landing-bounce-scale", "1.2"),
    ("effects.systray-drag.landing-duration-ms", "140"),
    ("effects.systray-drag.landing-glow", "5px"),
    (
        "effects.systray-drag.landing-glow-color",
        "{palette.primary.700}",
    ),
    ("effects.systray-drag.lift-duration-ms", "120"),
    ("effects.systray-drag.neighbor-duration-ms", "200"),
    ("effects.systray-drag.pickup-scale", "1.2"),
    ("effects.weather.enabled", "1"),
    ("effects.weather.wind-frequency", "63"),
    ("effects.weather.wind-intensity", "44"),
    ("effects.weather.wind-variability", "45"),
    // The border of the Bar, its own since it follows the Theme's otherwise (format 23).
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.bottom", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.left", "0px"),
];

const DARK_11_UNGLASSY_THEME_OVERRIDES: &[(&str, &str)] = &[
    ("bar.frame.border.width.bottom", "0px"),
    (
        "modules.common.chip.background.color",
        "color-mix(in srgb, {palette.plane.bg} calc({material.opacity} * 100%), transparent)",
    ),
    (
        "modules.common.chip.border.color",
        "color-mix(in srgb, {palette.border.subtle} calc({material.border.opacity} * 100%), transparent)",
    ),
    ("modules.common.chip.border.width", "0px"),
    ("modules.common.chip.enabled", "1"),
    ("modules.common.chip.radius", "{shape.radius}"),
    ("modules.common.chip.shadow.blur", "{material.blur}"),
    (
        "modules.common.chip.shadow.color",
        "color-mix(in srgb, #000000 calc({material.shadow-opacity} * 100%), transparent)",
    ),
    ("modules.common.chip.shadow.y", "2px"),
    ("bar.frame.padding.left", "10px"),
    ("bar.frame.padding.right", "10px"),
    ("palette.plane.bg", "#171717"),
    ("material.blur", "8px"),
    ("palette.border.default", "#525252"),
    ("palette.border.subtle", "#3a3a3a"),
    ("palette.feedback.danger", "#ed918a"),
    ("dock.background.blur-radius", "0px"),
    (
        "dock.frame.border.color",
        "color-mix(in srgb, {palette.border.default} 0%, transparent)",
    ),
    ("dock.frame.border.width.bottom", "0px"),
    ("dock.frame.border.width.left", "0px"),
    ("dock.frame.border.width.right", "0px"),
    ("dock.frame.border.width.top", "0px"),
    ("dock.frame.margin.bottom", "2px"),
    ("dock.frame.radius.bottom-left", "{shape.radius-sm}"),
    ("dock.frame.radius.bottom-right", "{shape.radius-sm}"),
    ("dock.frame.radius.top-left", "{shape.radius-sm}"),
    ("dock.frame.radius.top-right", "{shape.radius-sm}"),
    ("dock.frame.shadow.color", "#00000000"),
    ("dock.items.gap", "8px"),
    (
        "dock.items.background.color",
        "color-mix(in srgb, {palette.plane.bg} calc({material.opacity} * 100%), transparent)",
    ),
    (
        "dock.items.border.color",
        "color-mix(in srgb, {palette.border.subtle} calc({material.border.opacity} * 100%), transparent)",
    ),
    ("dock.items.margin", "2px"),
    ("dock.items.padding", "6px"),
    ("dock.items.shadow.blur", "{material.blur}"),
    (
        "dock.items.shadow.color",
        "color-mix(in srgb, #000000 calc({material.shadow-opacity} * 100%), transparent)",
    ),
    ("dock.frame.padding.bottom", "6px"),
    ("dock.frame.padding.top", "6px"),
    ("dock.modules.tray.gap", "4px"),
    ("dock.modules.tray.icon-size", "18px"),
    ("dock.modules.tray.size", "26px"),
    ("surfaces.flyout.geometry.anchor-gap", "12px"),
    ("surfaces.flyout.background.blur-radius", "0px"),
    ("surfaces.flyout.frame.border.width.bottom", "0px"),
    ("surfaces.flyout.frame.border.width.left", "0px"),
    ("surfaces.flyout.frame.border.width.right", "0px"),
    ("surfaces.flyout.frame.border.width.top", "0px"),
    (
        "surfaces.flyout.items.background.color",
        "color-mix(in srgb, {palette.plane.raised} 90%, transparent)",
    ),
    (
        "dock.modules.applications.indicators.focus.shadow.blur",
        "0px",
    ),
    ("bar.layout.gap", "4px"),
    ("dock.items.icon-size", "28px"),
    ("palette.feedback.info", "#66b8ef"),
    ("material.border.opacity", "0.9"),
    ("material.opacity", "0.9"),
    ("material.shadow-opacity", "0.5"),
    ("palette.feedback.ok", "#78c388"),
    (
        "dock.modules.applications.indicators.open-window.edge-offset",
        "2px",
    ),
    ("palette.plane.overlay", "#2d2d2d"),
    (
        "surfaces.overlay.background.color",
        "color-mix(in srgb, {palette.plane.surface} 86%, transparent)",
    ),
    (
        "surfaces.overlay.frame.border.color",
        "{palette.primary.500}",
    ),
    ("surfaces.overlay.geometry.inset", "40px"),
    ("surfaces.overlay.frame.radius", "{shape.radius}"),
    ("surfaces.panel.frame.border.width.bottom", "0px"),
    ("surfaces.panel.frame.border.width.left", "0px"),
    ("surfaces.panel.frame.border.width.right", "0px"),
    ("surfaces.panel.frame.border.width.top", "0px"),
    (
        "surfaces.common.background.color",
        "color-mix(in srgb, {palette.plane.surface} 90%, transparent)",
    ),
    ("palette.primary.200", "#b7ddff"),
    ("palette.primary.300", "#8dcaff"),
    ("palette.primary.400", "#67b9ff"),
    ("palette.primary.500", "#3eabff"),
    ("palette.primary.600", "#288dd8"),
    ("palette.primary.700", "#1c6fac"),
    ("shape.radius-lg", "16px"),
    ("shape.radius-sm", "4px"),
    ("palette.plane.raised", "#272727"),
    ("modules.separator.border.color", "{palette.plane.bg}"),
    ("modules.separator.border.width", "4px"),
    ("modules.separator.radius", "{shape.radius}"),
    ("modules.separator.width", "10px"),
    ("shell.background.blur-radius", "9px"),
    (
        "shell.background.color",
        "color-mix(in srgb, {palette.primary.500} 0%, transparent)",
    ),
    ("shell.background.grain.opacity", "0.01"),
    ("shell.background.grain.size", "32px"),
    ("shell.background.material", "off"),
    ("palette.plane.surface", "#202020"),
    ("palette.text.default", "#d6d6d6"),
    ("palette.text.muted", "#a6a6a6"),
    ("palette.text.strong", "#ffffff"),
    ("palette.feedback.warn", "#cfa954"),
    (
        "dock.modules.applications.indicators.counter.edge-offset",
        "2px",
    ),
    (
        "dock.modules.applications.indicators.counter.along-edge-offset",
        "0px",
    ),
    ("dock.modules.applications.indicators.edge-offset", "0px"),
    (
        "dock.modules.applications.indicators.focus.edge-offset",
        "4px",
    ),
    // Effects: each Theme its own motion (owner's decision of 6 Dec).
    ("effects.dock-organic-motion.magnification", "none"),
    ("effects.surface-motion.origin", "trigger"),
    ("effects.surface-motion.slide", "1"),
    ("effects.surface-motion.slide-distance", "16px"),
    ("effects.surface-motion.zoom", "0"),
    // The border of the Bar, its own since it follows the Theme's otherwise (format 23).
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.bottom", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.left", "0px"),
];

// The owner's Catppuccin Mocha profile as validated on 2026-10-19 (as for Dark 11 and
// Everforest): the shipped preset follows it, Dock indicators included, instead of the ones frozen in the other shipped Themes.
const CATPPUCCIN_MOCHA_THEME_OVERRIDES: &[(&str, &str)] = &[
    ("modules.common.chip.background.color", "#31324433"),
    ("modules.common.chip.border.color", "rgba(88, 91, 112, 0.3)"),
    ("modules.common.chip.enabled", "1"),
    ("modules.common.chip.size.inset", "0px"),
    ("modules.common.chip.padding.left", "4px"),
    ("modules.common.chip.padding.right", "4px"),
    ("modules.common.chip.radius", "4px"),
    ("bar.frame.border.width.bottom", "0px"),
    ("bar.frame.padding.bottom", "4px"),
    ("bar.frame.padding.top", "4px"),
    ("bar.app-icons.tint", "37"),
    ("dock.frame.margin.bottom", "3px"),
    ("dock.frame.padding.bottom", "8px"),
    ("dock.frame.padding.top", "8px"),
    (
        "dock.modules.applications.indicators.counter.along-edge-offset",
        "18px",
    ),
    (
        "dock.modules.applications.indicators.counter.dot.gap",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.counter.dot.size",
        "5px",
    ),
    (
        "dock.modules.applications.indicators.counter.edge-offset",
        "-14px",
    ),
    (
        "dock.modules.applications.indicators.counter.number-size",
        "6px",
    ),
    (
        "dock.modules.applications.indicators.counter.shadow.blur",
        "0px",
    ),
    ("dock.modules.applications.indicators.edge-offset", "1.5px"),
    (
        "dock.modules.applications.indicators.focus.edge-offset",
        "4px",
    ),
    ("dock.modules.applications.indicators.focus.height", "2px"),
    (
        "dock.modules.applications.indicators.focus.shadow.blur",
        "0px",
    ),
    ("dock.modules.applications.indicators.focus.width", "20px"),
    (
        "dock.modules.applications.indicators.open-window.edge-offset",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.open-window.height",
        "2px",
    ),
    (
        "dock.modules.applications.indicators.open-window.shadow.blur",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.open-window.width",
        "15px",
    ),
    ("material.border.opacity", "0.3"),
    ("material.opacity", "0.35"),
    ("material.shadow-opacity", "0.3"),
    ("bar.app-icons.contrast", "84"),
    ("dock.app-icons.contrast", "84"),
    ("bar.app-icons.enabled", "1"),
    ("dock.app-icons.enabled", "1"),
    ("bar.app-icons.saturation", "70"),
    ("dock.app-icons.saturation", "70"),
    ("dock.app-icons.tint", "30"),
    ("bar.app-icons.tint-color", "#805fae"),
    ("dock.app-icons.tint-color", "#805fae"),
    (
        "modules.separator.background.color",
        "rgba(217, 195, 255, 0.3)",
    ),
    (
        "modules.separator.border.color",
        "color-mix(in srgb, {palette.primary.500} 0%, transparent)",
    ),
    ("modules.separator.height", "26px"),
    ("modules.separator.width", "2px"),
    ("palette.border.default", "#585b70"),
    ("palette.border.subtle", "#45475a"),
    ("palette.feedback.danger", "#f38ba8"),
    ("palette.feedback.info", "#89b4fa"),
    ("palette.feedback.ok", "#a6e3a1"),
    ("palette.feedback.warn", "#f9e2af"),
    ("palette.plane.bg", "#11111b"),
    ("palette.plane.overlay", "#313244"),
    ("palette.plane.raised", "#1e1e2e"),
    ("palette.plane.surface", "#181825"),
    ("palette.primary.200", "#e4d4ff"),
    ("palette.primary.300", "#d9c3ff"),
    ("palette.primary.400", "#d2b5ff"),
    ("palette.primary.500", "#585b70"),
    ("palette.primary.600", "#a980d8"),
    ("palette.primary.700", "#805fae"),
    ("palette.text.default", "#bac2de"),
    ("palette.text.muted", "#9399b2"),
    ("palette.text.strong", "#cdd6f4"),
    ("shape.radius-lg", "8px"),
    ("shape.radius-sm", "4px"),
    ("shell.background.blur-radius", "11.25px"),
    ("shell.background.material", "blur"),
    (
        "shell.background.color",
        "color-mix(in srgb, {palette.plane.surface} 30%, transparent)",
    ),
    (
        "surfaces.flyout.background.color",
        "color-mix(in srgb, {palette.plane.surface} 47%, transparent)",
    ),
    (
        "dock.modules.applications.indicators.counter.dot.angle",
        "90",
    ),
    // Effects: each Theme its own motion (owner's decision of 6 Dec).
    ("effects.dock-app-response.attention", "pulse"),
    ("effects.dock-app-response.focus", "lift"),
    ("effects.dock-app-response.unpin", "pop"),
    ("effects.surface-motion.bounce", "1"),
    ("effects.surface-motion.bounce-overshoot", "2"),
    ("effects.surface-motion.fade-end", "0.6"),
    ("effects.surface-motion.zoom-end", "0.6"),
    // The border of the Bar, its own since it follows the Theme's otherwise (format 23).
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.bottom", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.left", "0px"),
];

// Catppuccin Latte: Mocha's structure (chips, separators, Dock indicators,
// radii) with the Latte palette, and Daylight's darkening hovers since the Theme is light. The
// accent is Latte's mauve where Mocha keeps a grey, so that it reads on a light ground.
// Mocha's tints are 30 to 47 % and its chips 33 %, which is only right for light ink: dark ink over
// a dark desktop was 1.2 to 1.7:1 (first report on 2026-11-18). The tints are 92 % here, the chips
// the raised plane at 69 %, and the ink (text, accent, feedback, text on the accent) is Latte's
// darkened until each pair keeps 4.5:1 over black and over white (`crate::theme_contrast`).
const CATPPUCCIN_LATTE_THEME_OVERRIDES: &[(&str, &str)] = &[
    ("modules.common.chip.background.color", "#eff1f5b0"),
    (
        "modules.common.chip.border.color",
        "rgba(172, 176, 190, 0.4)",
    ),
    ("modules.common.chip.enabled", "1"),
    ("modules.common.chip.size.inset", "0px"),
    ("modules.common.chip.padding.left", "4px"),
    ("modules.common.chip.padding.right", "4px"),
    ("modules.common.chip.radius", "4px"),
    ("bar.frame.border.width.bottom", "0px"),
    ("bar.frame.padding.bottom", "4px"),
    ("bar.frame.padding.top", "4px"),
    ("bar.app-icons.tint", "37"),
    ("dock.frame.margin.bottom", "3px"),
    ("dock.frame.padding.bottom", "8px"),
    ("dock.frame.padding.top", "8px"),
    (
        "dock.modules.applications.indicators.counter.along-edge-offset",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.counter.dot.gap",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.counter.dot.size",
        "5px",
    ),
    (
        "dock.modules.applications.indicators.counter.edge-offset",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.counter.number-size",
        "6px",
    ),
    (
        "dock.modules.applications.indicators.counter.shadow.blur",
        "0px",
    ),
    ("dock.modules.applications.indicators.edge-offset", "1.5px"),
    (
        "dock.modules.applications.indicators.focus.edge-offset",
        "4px",
    ),
    ("dock.modules.applications.indicators.focus.height", "2px"),
    (
        "dock.modules.applications.indicators.focus.shadow.blur",
        "0px",
    ),
    ("dock.modules.applications.indicators.focus.width", "20px"),
    (
        "dock.modules.applications.indicators.open-window.edge-offset",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.open-window.height",
        "2px",
    ),
    (
        "dock.modules.applications.indicators.open-window.shadow.blur",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.open-window.width",
        "15px",
    ),
    ("material.border.opacity", "0.3"),
    ("material.opacity", "0.35"),
    ("material.shadow-opacity", "0.3"),
    ("bar.app-icons.contrast", "84"),
    ("dock.app-icons.contrast", "84"),
    ("bar.app-icons.enabled", "1"),
    ("dock.app-icons.enabled", "1"),
    ("bar.app-icons.saturation", "85"),
    ("dock.app-icons.saturation", "85"),
    ("dock.app-icons.tint", "20"),
    (
        "modules.separator.background.color",
        "rgba(136, 57, 239, 0.25)",
    ),
    (
        "modules.separator.border.color",
        "color-mix(in srgb, {palette.primary.500} 0%, transparent)",
    ),
    ("modules.separator.height", "26px"),
    ("modules.separator.width", "2px"),
    ("palette.accent.on", "#eff1f5"),
    ("palette.border.default", "#acb0be"),
    ("palette.border.subtle", "#bcc0cc"),
    ("palette.feedback.danger", "#b50d31"),
    ("palette.feedback.info", "#0a4ed6"),
    ("palette.feedback.ok", "#29681c"),
    ("palette.feedback.warn", "#7e5010"),
    ("palette.plane.bg", "#dce0e8"),
    ("palette.plane.overlay", "#ccd0da"),
    ("palette.plane.raised", "#eff1f5"),
    ("palette.plane.surface", "#e6e9ef"),
    ("palette.primary.200", "#e3d3fb"),
    ("palette.primary.300", "#c9a8f7"),
    ("palette.primary.400", "#a875f3"),
    ("palette.primary.500", "#7418ec"),
    ("palette.primary.600", "#6d2ec0"),
    ("palette.primary.700", "#55249a"),
    ("palette.semantic.elevated", "rgba(0, 0, 0, .045)"),
    ("palette.semantic.elevated-hover", "rgba(0, 0, 0, .08)"),
    ("palette.semantic.on-notification", "#eff1f5"),
    ("palette.text.default", "#454861"),
    ("palette.text.muted", "#545770"),
    ("palette.text.strong", "#383a50"),
    ("shape.radius-lg", "8px"),
    ("shape.radius-sm", "4px"),
    ("shell.background.blur-radius", "11.25px"),
    ("shell.background.material", "blur"),
    (
        "shell.background.color",
        "color-mix(in srgb, {palette.plane.surface} 92%, transparent)",
    ),
    // Effects: each Theme its own motion (owner's decision of 6 Dec).
    ("effects.dock-app-response.attention", "pulse"),
    ("effects.dock-app-response.focus", "lift"),
    ("effects.dock-app-response.unpin", "pop"),
    ("effects.surface-motion.bounce", "1"),
    ("effects.surface-motion.bounce-overshoot", "2"),
    ("effects.surface-motion.fade-end", "0.6"),
    ("effects.surface-motion.zoom-end", "0.6"),
    // The border of the Bar, its own since it follows the Theme's otherwise (format 23).
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.bottom", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.left", "0px"),
];

/// The owner's Red profile of 2026-12-30: dark neutrals and a deep red accent, a thin Shell, a bare Dock
/// whose items carry their own ground and contour.
const RED_THEME_OVERRIDES: &[(&str, &str)] = &[
    ("bar.app-icons.tint", "73"),
    ("bar.frame.border.color.bottom", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.width.bottom", "2px"),
    ("bar.frame.border.width.left", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.padding.left", "17px"),
    ("bar.frame.padding.right", "17px"),
    ("bar.layout.gap", "17px"),
    ("bar.modules.applications.gap", "7px"),
    ("bar.modules.applications.icon-size", "22px"),
    ("bar.modules.tray.gap", "7px"),
    ("bar.modules.tray.icon-size", "19px"),
    ("bar.modules.tray.size", "24px"),
    ("density.preset", "airy"),
    ("dock.background.color", "#08090a00"),
    ("dock.background.material", "off"),
    (
        "dock.frame.border.color",
        "color-mix(in srgb, {palette.primary.500} 0%, transparent)",
    ),
    ("dock.frame.padding.bottom", "5px"),
    ("dock.frame.padding.left", "14px"),
    ("dock.frame.padding.right", "14px"),
    ("dock.frame.padding.top", "5px"),
    ("dock.frame.shadow.color", "#00000000"),
    (
        "dock.items.background.color",
        "color-mix(in srgb, {palette.plane.raised} 78%, transparent)",
    ),
    ("dock.items.border.width", "2px"),
    ("dock.items.gap", "18px"),
    ("dock.items.icon-size", "38px"),
    ("dock.items.shadow.blur", "6px"),
    (
        "dock.items.shadow.color",
        "color-mix(in srgb, {palette.plane.bg} 80%, transparent)",
    ),
    ("dock.items.shadow.y", "0px"),
    (
        "dock.modules.applications.indicators.counter.along-edge-offset",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.counter.dot.gap",
        "5px",
    ),
    (
        "dock.modules.applications.indicators.counter.dot.size",
        "5px",
    ),
    (
        "dock.modules.applications.indicators.counter.padding",
        "2px",
    ),
    ("dock.modules.applications.indicators.counter.radius", "2px"),
    (
        "dock.modules.applications.indicators.counter.shadow.blur",
        "0px",
    ),
    ("dock.modules.applications.indicators.focus.height", "5px"),
    (
        "dock.modules.applications.indicators.focus.shadow.blur",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.focus.shadow.color",
        "color-mix(in srgb, {palette.primary.200} 0%, transparent)",
    ),
    ("dock.modules.applications.indicators.focus.width", "24px"),
    (
        "dock.modules.applications.indicators.open-window.shadow.blur",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.open-window.shadow.color",
        "color-mix(in srgb, {palette.primary.500} 0%, transparent)",
    ),
    (
        "dock.modules.applications.indicators.open-window.width",
        "14px",
    ),
    ("dock.modules.tray.gap", "8px"),
    ("dock.modules.tray.icon-size", "26px"),
    ("dock.modules.tray.size", "38px"),
    ("icons.pack", "lucide"),
    ("material.blur", "6px"),
    ("material.border.opacity", "0.6"),
    ("material.border.width", "0px"),
    ("material.opacity", "0.75"),
    ("material.shadow-opacity", "0.5"),
    (
        "modules.common.chip.background.color",
        "color-mix(in srgb, {palette.plane.raised} 0%, transparent)",
    ),
    (
        "modules.common.chip.border.color",
        "color-mix(in srgb, {palette.border.subtle} 36%, transparent)",
    ),
    ("modules.common.chip.border.width", "0px"),
    ("modules.common.chip.shadow.blur", "17px"),
    ("modules.common.chip.shadow.color", "#00000000"),
    ("modules.common.chip.size.inset", "3px"),
    ("modules.separator.border.color", "{palette.primary.300}"),
    ("modules.separator.shadow.blur", "0px"),
    ("modules.separator.width", "4px"),
    ("palette.feedback.danger", "#c2504c"),
    ("palette.feedback.info", "#0082c0"),
    ("palette.feedback.ok", "#1f9248"),
    ("palette.feedback.warn", "#9a7300"),
    ("palette.primary.200", "#efaea6"),
    ("palette.primary.300", "#e47f75"),
    ("palette.primary.400", "#d7554d"),
    ("palette.primary.500", "#c6302e"),
    ("palette.primary.600", "#a81f20"),
    ("palette.primary.700", "#841516"),
    ("palette.semantic.text", "#8e1d1e"),
    ("palette.semantic.text-muted", "#994849"),
    ("palette.semantic.text-strong", "#7a1a1b"),
    ("palette.text.default", "{palette.primary.500}"),
    ("palette.text.muted", "#9b4445"),
    ("palette.text.strong", "{palette.primary.500}"),
    ("shape.radius", "12px"),
    ("shape.radius-lg", "25px"),
    ("shape.radius-sm", "6px"),
    ("shell.background.blur-radius", "8px"),
    ("shell.background.color", "rgba(124, 0, 0, 0.06)"),
    ("shell.background.custom-glass.preset", "custom"),
    ("shell.background.custom-glass.refraction", "5"),
    ("shell.background.grain.opacity", "0.2"),
    ("shell.background.grain.size", "144px"),
    ("shell.background.material", "thin"),
    (
        "surfaces.common.items.background.color",
        "color-mix(in srgb, {palette.plane.raised} 10%, transparent)",
    ),
    ("surfaces.flyout.frame.radius", "{shape.radius}"),
    ("surfaces.panel.geometry.height", "870px"),
    ("surfaces.panel.geometry.width", "520px"),
];

/// The owner's Windy glass profile of 2026-12-30: the lens Glass of Vivid Neon without its neon, under
/// the Weather Effect, with strong wind, rain and lightning.
const WINDY_GLASS_THEME_OVERRIDES: &[(&str, &str)] = &[
    ("bar.frame.border.color.bottom", "{palette.primary.500}"),
    ("bar.frame.border.color.left", "{palette.primary.500}"),
    ("bar.frame.border.color.right", "{palette.primary.500}"),
    ("bar.frame.border.color.top", "{palette.primary.500}"),
    ("bar.frame.border.width.bottom", "0px"),
    ("bar.frame.border.width.left", "0px"),
    ("bar.frame.border.width.right", "0px"),
    ("bar.frame.border.width.top", "0px"),
    ("bar.frame.padding.left", "10px"),
    ("bar.frame.padding.right", "10px"),
    ("bar.layout.gap", "20px"),
    (
        "dock.frame.border.color",
        "color-mix(in srgb, #a84b4b calc({material.border.opacity} * 100%), transparent)",
    ),
    ("dock.frame.margin.bottom", "6px"),
    ("dock.frame.padding.bottom", "6px"),
    ("dock.frame.padding.top", "6px"),
    ("dock.frame.radius.bottom-left", "{shape.radius-lg}"),
    ("dock.frame.radius.bottom-right", "{shape.radius-lg}"),
    ("dock.frame.radius.top-left", "{shape.radius-lg}"),
    ("dock.frame.radius.top-right", "{shape.radius-lg}"),
    ("dock.items.icon-size", "26px"),
    (
        "dock.modules.applications.indicators.counter.along-edge-offset",
        "0px",
    ),
    (
        "dock.modules.applications.indicators.counter.edge-offset",
        "4px",
    ),
    (
        "dock.modules.applications.indicators.focus.edge-offset",
        "4px",
    ),
    ("dock.modules.applications.indicators.focus.width", "20px"),
    ("dock.modules.tray.gap", "4px"),
    ("dock.modules.tray.icon-size", "18px"),
    ("dock.modules.tray.size", "26px"),
    ("effects.dock-app-response.color", "{shell.neon.primary}"),
    ("effects.dock-app-response.duration", "300"),
    ("effects.dock-app-response.focus", "lift"),
    ("effects.dock-app-response.follow-arrival-impact", "0.01"),
    ("effects.dock-app-response.follow-duration-ms", "500"),
    (
        "effects.dock-app-response.follow-hide-open-indicator-at-percent",
        "90",
    ),
    ("effects.dock-app-response.follow-inertia", "0.61"),
    (
        "effects.dock-app-response.follow-minimum-arrival-scale",
        "0.5",
    ),
    ("effects.dock-app-response.follow-stretch-force", "0.01"),
    ("effects.dock-app-response.follow-stretch-limit", "5"),
    ("effects.dock-app-response.intensity", "1.8"),
    ("effects.dock-app-response.spread", "15px"),
    ("effects.dock-app-response.ungroup", "zap"),
    ("effects.dock-app-response.unpin", "zap"),
    ("effects.dock-organic-motion.edge-margin", "15px"),
    ("effects.dock-organic-motion.edge-smoothness", "1.8"),
    ("effects.dock-organic-motion.influence", "160px"),
    ("effects.dock-organic-motion.magnification-scale", "2.15"),
    (
        "effects.dock-organic-motion.neighbor-pop-duration-ms",
        "320",
    ),
    ("effects.dock-organic-motion.pickup-scale", "1.6"),
    ("effects.dock-organic-motion.relax-duration-ms", "70"),
    ("effects.dock-organic-motion.rise", "25px"),
    ("effects.dock-organic-motion.spring", "0.1"),
    ("effects.dock-organic-motion.tilt", "1.5"),
    ("effects.dock-organic-motion.tilt-limit", "40"),
    ("effects.liquid.amount", "0.8"),
    ("effects.liquid.bar", "1"),
    ("effects.liquid.damping", "1"),
    ("effects.liquid.enabled", "1"),
    ("effects.liquid.flyout", "1"),
    ("effects.liquid.highlights", "0.5"),
    ("effects.liquid.overlay", "1"),
    ("effects.liquid.panel", "1"),
    ("effects.liquid.stiffness", "300"),
    ("effects.liquid.wake-strength", "1.35"),
    ("effects.liquid.wake-width", "1.3"),
    ("effects.liquid.wave-speed", "500"),
    ("effects.surface-motion.enter-duration", "300"),
    ("effects.surface-motion.exit-bounce", "1"),
    ("effects.surface-motion.exit-bounce-end", "0.26"),
    ("effects.surface-motion.exit-bounce-overshoot", "9.5"),
    ("effects.surface-motion.exit-bounce-start", "0"),
    ("effects.surface-motion.exit-duration", "920"),
    ("effects.surface-motion.exit-fade", "0"),
    ("effects.surface-motion.exit-fade-curve-x1", "0.8"),
    ("effects.surface-motion.exit-fade-curve-x2", "0.8"),
    ("effects.surface-motion.exit-fade-curve-y1", "0"),
    ("effects.surface-motion.exit-fade-curve-y2", "0.2"),
    ("effects.surface-motion.exit-folds-count", "3"),
    ("effects.surface-motion.exit-folds-curve-x1", "0.75"),
    ("effects.surface-motion.exit-folds-curve-x2", "0.75"),
    ("effects.surface-motion.exit-folds-curve-y1", "0"),
    ("effects.surface-motion.exit-folds-curve-y2", "0.9"),
    ("effects.surface-motion.exit-folds-depth", "0.8"),
    ("effects.surface-motion.exit-funnel-bend-end", "0.25"),
    ("effects.surface-motion.exit-funnel-curve-x1", "0.75"),
    ("effects.surface-motion.exit-funnel-curve-x2", "0.75"),
    ("effects.surface-motion.exit-funnel-curve-y1", "0"),
    ("effects.surface-motion.exit-funnel-curve-y2", "0.9"),
    ("effects.surface-motion.exit-funnel-neck", "0"),
    ("effects.surface-motion.exit-funnel-sides-x1", "0.55"),
    ("effects.surface-motion.exit-funnel-sides-x2", "0.68"),
    ("effects.surface-motion.exit-funnel-sides-y1", "0.06"),
    ("effects.surface-motion.exit-funnel-sides-y2", "0.19"),
    ("effects.surface-motion.exit-funnel-slide-start", "0.25"),
    ("effects.surface-motion.exit-rotation-angle", "0"),
    ("effects.surface-motion.exit-rotation-curve-x1", "0.42"),
    ("effects.surface-motion.exit-rotation-curve-x2", "1"),
    ("effects.surface-motion.exit-rotation-curve-y1", "0"),
    ("effects.surface-motion.exit-rotation-turns", "2"),
    ("effects.surface-motion.exit-slide", "1"),
    ("effects.surface-motion.exit-slide-curve-x1", "0.36"),
    ("effects.surface-motion.exit-slide-curve-x2", "0.77"),
    ("effects.surface-motion.exit-slide-curve-y1", "-1"),
    ("effects.surface-motion.exit-slide-curve-y2", "2"),
    ("effects.surface-motion.exit-slide-distance", "0px"),
    ("effects.surface-motion.exit-slide-start", "0.25"),
    ("effects.surface-motion.exit-tilt", "1"),
    ("effects.surface-motion.exit-tilt-curve-x1", "0.8"),
    ("effects.surface-motion.exit-tilt-curve-x2", "0.8"),
    ("effects.surface-motion.exit-tilt-curve-y1", "0"),
    ("effects.surface-motion.exit-tilt-curve-y2", "0.2"),
    ("effects.surface-motion.exit-tilt-x", "-60"),
    ("effects.surface-motion.exit-waves-amplitude", "60px"),
    ("effects.surface-motion.exit-waves-count", "6"),
    ("effects.surface-motion.exit-waves-speed", "4"),
    ("effects.surface-motion.exit-waves-start", "0.56"),
    ("effects.surface-motion.exit-zoom-curve-x1", "0.8"),
    ("effects.surface-motion.exit-zoom-curve-x2", "1"),
    ("effects.surface-motion.exit-zoom-curve-y1", "0"),
    ("effects.surface-motion.exit-zoom-curve-y2", "-0.04"),
    ("effects.surface-motion.exit-zoom-from", "0.34"),
    ("effects.surface-motion.fade", "0"),
    ("effects.surface-motion.folds-curve-x1", "0.25"),
    ("effects.surface-motion.folds-curve-x2", "0.25"),
    ("effects.surface-motion.folds-curve-y1", "0.1"),
    ("effects.surface-motion.funnel", "1"),
    ("effects.surface-motion.funnel-bend-end", "0.25"),
    ("effects.surface-motion.funnel-curve-x1", "0.25"),
    ("effects.surface-motion.funnel-curve-x2", "0.25"),
    ("effects.surface-motion.funnel-curve-y1", "0.1"),
    ("effects.surface-motion.funnel-neck", "0"),
    ("effects.surface-motion.funnel-sides-x1", "0.55"),
    ("effects.surface-motion.funnel-sides-x2", "0.68"),
    ("effects.surface-motion.funnel-sides-y1", "0.06"),
    ("effects.surface-motion.funnel-sides-y2", "0.19"),
    ("effects.surface-motion.funnel-slide-start", "0.25"),
    ("effects.surface-motion.origin", "trigger"),
    ("effects.surface-motion.rotation-angle", "0"),
    ("effects.surface-motion.rotation-curve-x1", "0"),
    ("effects.surface-motion.rotation-curve-x2", "0.58"),
    ("effects.surface-motion.rotation-curve-y1", "0"),
    ("effects.surface-motion.rotation-turns", "2"),
    ("effects.surface-motion.slide-curve-x1", "0.25"),
    ("effects.surface-motion.slide-curve-x2", "0.25"),
    ("effects.surface-motion.slide-curve-y1", "0.1"),
    ("effects.surface-motion.slide-distance", "24px"),
    ("effects.surface-motion.slide-end", "0.6"),
    ("effects.surface-motion.tilt-x", "-60"),
    ("effects.surface-motion.waves-amplitude", "14px"),
    ("effects.surface-motion.zoom", "0"),
    ("effects.surface-motion.zoom-from", "0.85"),
    ("effects.systray-drag.drop-arc", "10px"),
    ("effects.systray-drag.drop-duration-ms", "250"),
    ("effects.systray-drag.ghost-background", "#2d2d2d00"),
    ("effects.systray-drag.ghost-radius", "{shape.radius-sm}"),
    (
        "effects.systray-drag.indicator-color",
        "{palette.primary.700}",
    ),
    ("effects.systray-drag.indicator-glow", "5px"),
    ("effects.systray-drag.insertion-duration-ms", "200"),
    ("effects.systray-drag.landing-bounce-scale", "1.2"),
    ("effects.systray-drag.landing-duration-ms", "140"),
    ("effects.systray-drag.landing-glow", "5px"),
    (
        "effects.systray-drag.landing-glow-color",
        "{palette.primary.700}",
    ),
    ("effects.systray-drag.lift-duration-ms", "120"),
    ("effects.systray-drag.neighbor-duration-ms", "200"),
    ("effects.systray-drag.pickup-scale", "1.2"),
    ("effects.weather.enabled", "1"),
    ("effects.weather.lightning", "1"),
    ("effects.weather.lightning-bolt", "0"),
    ("effects.weather.lightning-flash", "64"),
    ("effects.weather.lightning-frequency", "48"),
    ("effects.weather.lightning-tint", "13"),
    ("effects.weather.rain", "1"),
    ("effects.weather.rain-impact", "73"),
    ("effects.weather.rain-intensity", "82"),
    ("effects.weather.rain-size", "61"),
    ("effects.weather.rain-speed", "37"),
    ("effects.weather.wind-frequency", "68"),
    ("effects.weather.wind-intensity", "83"),
    ("effects.weather.wind-variability", "77"),
    ("modules.separator.border.color", "{palette.primary.500}"),
    ("palette.border.default", "#525252"),
    ("palette.border.subtle", "#3a3a3a"),
    ("palette.plane.bg", "#171717"),
    ("palette.plane.overlay", "#2d2d2d"),
    ("palette.plane.raised", "#272727"),
    ("palette.plane.surface", "#202020"),
    ("palette.primary.200", "#b59ac7"),
    ("palette.primary.300", "#8f63aa"),
    ("palette.primary.400", "#703590"),
    ("palette.primary.500", "#550377"),
    ("palette.primary.600", "#460063"),
    ("palette.primary.700", "#35004c"),
    ("palette.text.default", "#d6d6d6"),
    ("palette.text.muted", "#a6a6a6"),
    ("palette.text.strong", "#ffffff"),
    ("shell.background.blur-radius", "0px"),
    (
        "shell.background.color",
        "color-mix(in srgb, {palette.plane.surface} 16%, transparent)",
    ),
    ("shell.background.custom-glass.content-depth", "0"),
    ("shell.background.custom-glass.content-tone", "0.77"),
    ("shell.background.custom-glass.curve", "0.11"),
    ("shell.background.custom-glass.dark-edge", "0.33"),
    ("shell.background.custom-glass.depth", "10.5px"),
    ("shell.background.custom-glass.dispersion", "0.53"),
    ("shell.background.custom-glass.inner-shade", "0.26"),
    ("shell.background.custom-glass.light-floor", "0.05"),
    ("shell.background.custom-glass.light-spill", "0.81"),
    ("shell.background.custom-glass.magnify", "1.11"),
    ("shell.background.custom-glass.outer-ring", "5.5px"),
    ("shell.background.custom-glass.preset", "vivid-glass"),
    ("shell.background.custom-glass.refraction", "18.5"),
    ("shell.background.custom-glass.rim", "0.09"),
    ("shell.background.custom-glass.rim-width", "2px"),
    ("shell.background.custom-glass.saturation", "1.18"),
    ("shell.background.grain.opacity", "0"),
    ("shell.background.grain.size", "8px"),
    ("shell.background.material", "custom-glass"),
    ("shell.chromatic-motion.amount", "3px"),
    ("shell.chromatic-motion.fluidity", "21"),
    ("shell.chromatic-motion.frequency", "0.2"),
    ("shell.chromatic-motion.image-preservation", "56"),
    ("shell.chromatic-motion.mix", "67"),
    ("shell.chromatic-motion.pattern", "flicker"),
    ("shell.chromatic-motion.primary", "#ffe014"),
    ("shell.chromatic-motion.scale", "58"),
    ("shell.chromatic-motion.secondary", "#611176"),
    ("shell.chromatic-motion.speed", "1"),
    ("shell.chromatic-motion.target", "neon"),
    ("shell.neon.primary", "#00ffe7"),
    ("shell.neon.secondary", "#f100ff"),
    ("shell.neon.separation", "5.5px"),
    ("surfaces.common.background.blur-radius", "27.25px"),
    (
        "surfaces.common.items.background.color",
        "color-mix(in srgb, {palette.plane.raised} 41%, transparent)",
    ),
    ("surfaces.flyout.geometry.anchor-gap", "12px"),
];

const BUNDLED_THEME_PRESETS: &[BundledThemePreset] = &[
    BundledThemePreset {
        id: BASE_THEME_ID,
        name: "Gloof",
        author: "gloof",
        description: GLOOF_DESCRIPTION,
        source: "gloof",
        colors: GLOOF_THEME_OVERRIDES,
    },
    BundledThemePreset {
        id: "daylight",
        name: "Daylight",
        author: "gloof",
        description: "A light, warm Theme: milky frosted glass, warm neutrals and gloof's orchid.",
        source: "gloof",
        colors: DAYLIGHT_THEME_OVERRIDES,
    },
    BundledThemePreset {
        id: "nord",
        name: "Nord",
        author: "Nord / gloof adaptation",
        description: "An arctic, north-bluish dark Theme adapted from Nord.",
        source: "https://www.nordtheme.com/docs/colors-and-palettes",
        colors: NORD_THEME_OVERRIDES,
    },
    BundledThemePreset {
        id: "catppuccin-mocha",
        name: "Catppuccin Mocha",
        author: "Catppuccin / gloof adaptation",
        description: "A soothing pastel dark Theme adapted from Catppuccin Mocha.",
        source: "https://catppuccin.com/palette/",
        colors: CATPPUCCIN_MOCHA_THEME_OVERRIDES,
    },
    BundledThemePreset {
        id: "catppuccin-latte",
        name: "Catppuccin Latte",
        author: "Catppuccin / gloof adaptation",
        description: "A soothing pastel light Theme adapted from Catppuccin Latte.",
        source: "https://catppuccin.com/palette/",
        colors: CATPPUCCIN_LATTE_THEME_OVERRIDES,
    },
    BundledThemePreset {
        id: "everforest",
        name: "Everforest",
        author: "sainnhe / gloof adaptation",
        description: "A warm, green-led Theme adapted from Everforest Dark Medium.",
        source: "https://github.com/sainnhe/everforest/blob/master/palette.md",
        colors: EVERFOREST_THEME_OVERRIDES,
    },
    BundledThemePreset {
        id: "windows-11-dark",
        name: "Dark 11 Glassy",
        author: "gloof",
        description: "A gloof adaptation of Windows 11 dark neutrals and Fluent blue.",
        source: "https://learn.microsoft.com/windows/apps/design/signature-experiences/color",
        colors: WINDOWS_11_DARK_THEME_OVERRIDES,
    },
    BundledThemePreset {
        id: "dark-11-unglassy",
        name: "Dark 11 Unglassy",
        author: "gloof",
        description: "An opaque, material-free Dark 11 composition.",
        source: "https://learn.microsoft.com/windows/apps/design/signature-experiences/color",
        colors: DARK_11_UNGLASSY_THEME_OVERRIDES,
    },
    BundledThemePreset {
        id: "vivid-neon",
        name: "Vivid Neon",
        author: "gloof",
        description: "A vivid Dark 11: lens Glass, neon contours and a flickering chromatic motion.",
        source: "https://learn.microsoft.com/windows/apps/design/signature-experiences/color",
        colors: VIVID_NEON_THEME_OVERRIDES,
    },
    BundledThemePreset {
        id: "red",
        name: "Red",
        author: "gloof",
        description: "A simple dark and red Theme, with a bit of glass.",
        source: "gloof",
        colors: RED_THEME_OVERRIDES,
    },
    BundledThemePreset {
        id: "windy-glass",
        name: "Windy glass",
        author: "gloof",
        description: "Clear lens Glass in bad weather: wind, rain and lightning.",
        source: "gloof",
        colors: WINDY_GLASS_THEME_OVERRIDES,
    },
];

/// A sparse Theme layer shipped inside gloof. Installed on every library like a bundled
/// preset: a fresh profile gets it, deleting it is remembered in `dismissed_bundled`, and
/// `bundled_originals` keeps the shipped document for "restore".
struct BundledThemeLayer {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    values: &'static [(&'static str, &'static str)],
}

const BUNDLED_LAYER_AUTHOR: &str = "gloof";

/// The `version` every shipped document carries. The format requires one in `major.minor.patch`
/// form, and earlier builds refuse a document without it, so it stays, but it never changes and
/// nothing shows it: a shipped Theme shows the gloof release that shipped its values, from
/// `assets/shipped-theme-stamps.json`.
const SHIPPED_DOCUMENT_VERSION: &str = "1.0.0";

const BUNDLED_THEME_LAYERS: &[BundledThemeLayer] = &[
    BundledThemeLayer {
        id: "compact-dock",
        name: "Compact dock",
        description: "A tighter Dock: smaller icons, narrower gaps and a slimmer frame.",
        values: &[
            ("dock.items.icon-size", "28px"),
            ("dock.items.gap", "8px"),
            ("dock.frame.padding.top", "2px"),
            ("dock.frame.padding.bottom", "2px"),
            ("dock.frame.padding.left", "8px"),
            ("dock.frame.padding.right", "8px"),
        ],
    },
    BundledThemeLayer {
        id: "frosted-dock",
        name: "Frosted dock",
        description: "A frosted-glass Dock: strong blur and a light fill.",
        values: &[
            ("dock.background.blur-radius", "48px"),
            (
                "dock.background.color",
                "color-mix(in srgb, {palette.plane.surface} 35%, transparent)",
            ),
            (
                "dock.frame.border.color",
                "color-mix(in srgb, {palette.primary.500} 45%, transparent)",
            ),
        ],
    },
    BundledThemeLayer {
        id: "wide-dock",
        name: "Wide dock",
        description: "Stretches the Dock frame across the whole width of the screen.",
        values: &[("dock.frame.extent", "fill")],
    },
];

/// Layers gloof no longer ships: their shipped documents, so that an
/// untouched copy left by an earlier version can be recognised. On load, a retired layer is removed
/// only when it is still the shipped document (provenance `bundled`, same values) and inactive: a
/// copy the user edited, or one that is active, stays as an ordinary layer the user can delete, so
/// no composition ever points at a missing layer and no look changes behind the user's back.
const RETIRED_THEME_LAYERS: &[(&str, &[(&str, &str)])] = &[
    (
        "sharp-corners",
        &[
            ("shape.radius", "0px"),
            ("shape.radius-sm", "0px"),
            ("shape.radius-lg", "0px"),
        ],
    ),
    (
        "soft-shadows",
        &[
            ("material.shadow-opacity", "0.25"),
            ("dock.frame.shadow-opacity", "0.35"),
            ("dock.items.shadow.opacity", "0.3"),
            ("dock.items.shadow.blur", "24px"),
        ],
    ),
];

/// A retired layer's shipped values as the format 11 migration writes them: a copy left by
/// an earlier version is migrated when the library opens, before it is recognised. The table above
/// keeps its former ids, they are the data the recognition rests on.
fn retired_layer_values_migrated(values: &[(&str, &str)]) -> BTreeMap<String, String> {
    let mut migrated: BTreeMap<String, String> = values
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    crate::theme_alpha::fold_alpha_into_colors(&mut migrated, true, &mut Vec::new());
    crate::theme_layer_opacity::fold_layer_opacity(&mut migrated, true, &mut Vec::new());
    migrated
}

/// `profile` is the untouched shipped copy of a retired layer, as shipped or as the migration of the
/// format 11 left it.
fn is_retired_shipped_layer(profile: &ThemeProfile) -> bool {
    profile.kind == ThemeProfileKind::Layer
        && profile
            .provenance
            .as_ref()
            .is_some_and(|provenance| provenance.source == "bundled")
        && RETIRED_THEME_LAYERS.iter().any(|(id, values)| {
            *id == profile.id
                && ((profile.values.len() == values.len()
                    && values.iter().all(|(key, value)| {
                        profile.values.get(*key).map(String::as_str) == Some(*value)
                    }))
                    || profile.values == retired_layer_values_migrated(values))
        })
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ThemeProvenance {
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ThemeProfile {
    pub format: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "is_base_theme_kind")]
    pub kind: ThemeProfileKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<ThemeProvenance>,
    pub values: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ThemeLibraryState {
    format: u32,
    active_theme: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    active_layers: Vec<String>,
    /// Where each targeted layer applies: a layer id to the instances or types it
    /// reaches. A layer that is not in the table applies everywhere. Kept when the layer is turned
    /// off, so that turning it back on restores the same reach. Absent from a library that never
    /// targeted a layer: the file reads and writes as before.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    layer_targets: LayerTargets,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    dismissed_bundled: BTreeSet<String>,
    /// Read and ignored. Builds from 29 September to 16 October 2026 recorded here that the one-off
    /// legacy-CSS migration (`theme.css` & co into a "Migrated CSS edits" layer) had
    /// run; that migration is gone, but real `library.toml` files still carry the key and
    /// the struct refuses unknown ones. Never written back.
    #[serde(default, rename = "legacy_css_migrated", skip_serializing)]
    _legacy_css_migrated: bool,
}

/// The prefix of a target that names a type of surface (`type:dock`, `type:bar`).
pub(crate) const TYPE_PREFIX: &str = "type:";

/// The reach of the layers that do not apply everywhere: layer id to targets, each an
/// instance name (`dock-right`) or a type (`dock`, `bar`), sorted and without repeats.
pub(crate) type LayerTargets = BTreeMap<String, Vec<String>>;

/// The one rule of reach, shared by every producer of a style: a layer with no entry (`None`)
/// applies everywhere, popups included; one with targets applies to the surface `name` of type
/// `kind` when it lists the name, or `type:<kind>`. The type has a form of its own, which a name
/// (`[a-z0-9_-]`) cannot have: an instance called `dock` is not the Docks. A surface with no type (the popups, one for all) is reached by the
/// layers that apply everywhere only.
pub(crate) fn layer_reaches(targets: Option<&[String]>, kind: Option<&str>, name: &str) -> bool {
    match targets {
        None => true,
        Some(list) => {
            kind.is_some()
                && list.iter().any(|t| {
                    t == name
                        || t.strip_prefix(TYPE_PREFIX)
                            .is_some_and(|ty| Some(ty) == kind)
                })
        }
    }
}

/// Whether `target` can name an instance (a configuration surface name) or a type (`dock`, `bar`):
/// the slug of a surface name.
pub(crate) fn is_valid_target(target: &str) -> bool {
    if let Some(ty) = target.strip_prefix(TYPE_PREFIX) {
        return matches!(ty, "bar" | "dock");
    }
    !target.is_empty()
        && target.len() <= 64
        && target.as_bytes()[0].is_ascii_alphanumeric()
        && target.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
        })
}

/// `targets` sorted and without repeats, the empty lists dropped: a list that names nothing is no
/// entry.
pub(crate) fn normalized_targets(targets: &LayerTargets) -> LayerTargets {
    targets
        .iter()
        .filter_map(|(id, list)| {
            let list: BTreeSet<&String> = list.iter().collect();
            (!list.is_empty()).then(|| (id.clone(), list.into_iter().cloned().collect()))
        })
        .collect()
}

impl ThemeLibraryState {
    fn new(
        active_theme: String,
        active_layers: Vec<String>,
        layer_targets: LayerTargets,
        dismissed_bundled: BTreeSet<String>,
    ) -> Self {
        Self {
            format: FORMAT_VERSION,
            active_theme,
            active_layers,
            layer_targets,
            dismissed_bundled,
            _legacy_css_migrated: false,
        }
    }
}

#[derive(Clone, Debug)]
struct StoredTheme {
    profile: ThemeProfile,
    revision: String,
    body: String,
}

#[derive(Debug)]
pub(crate) struct PreparedThemeProfile {
    id: String,
    previous_body: Option<String>,
    updated_body: String,
    profile: ThemeProfile,
    revision: String,
}

impl PreparedThemeProfile {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn revision(&self) -> &str {
        &self.revision
    }

    pub(crate) fn name(&self) -> &str {
        &self.profile.name
    }

    pub(crate) fn values(&self) -> &BTreeMap<String, String> {
        &self.profile.values
    }

    pub(crate) fn description(&self) -> Option<&str> {
        self.profile.description.as_deref()
    }

    /// The same document at `version`: what accepting an update does to the version a Theme shows.
    pub(crate) fn with_version(mut self, version: &str) -> Result<Self, String> {
        self.profile.version = version.to_owned();
        self.updated_body = serialize(&self.profile)?;
        self.revision = revision(self.updated_body.as_bytes());
        Ok(self)
    }
}

/// The removal of a layer's document, ready to be written ([`ThemeLibrary::prepare_layer_removal`]).
#[derive(Debug)]
pub(crate) struct PreparedThemeRemoval {
    id: String,
    previous_body: String,
    /// The layer ships with gloof: removing it is remembered in `dismissed_bundled`,
    /// which the composition written by the same save carries.
    shipped: bool,
}

impl PreparedThemeRemoval {
    /// The layer is one gloof ships.
    pub(crate) fn is_shipped(&self) -> bool {
        self.shipped
    }
}

#[derive(Debug)]
pub(crate) struct PreparedThemeActivation {
    /// `library.toml` as it was before this activation, for [`ThemeLibrary::rollback_activation`].
    previous_body: String,
    updated_body: String,
    active_theme: String,
    active_layers: Vec<String>,
    layer_targets: LayerTargets,
    /// The shipped Themes and layers the user removed, this one included.
    dismissed_bundled: BTreeSet<String>,
}

/// The document a shipped Theme or layer had when the user accepted it last, ready to be written
/// ([`ThemeLibrary::prepare_reference`]).
#[derive(Debug)]
pub(crate) struct PreparedReference {
    id: String,
    /// The reference as it was on disk (`None`: there was none).
    previous_body: Option<String>,
    updated_body: String,
    profile: ThemeProfile,
}

#[derive(Debug)]
pub(crate) struct ThemeLibrary {
    root: PathBuf,
    state: ThemeLibraryState,
    themes: BTreeMap<String, StoredTheme>,
    bundled_originals: BTreeMap<String, ThemeProfile>,
    /// For each shipped document that is installed, the document accepted last. A
    /// document without one has no update to offer.
    references: BTreeMap<String, ThemeProfile>,
    /// See [`ThemeLibrary::take_surface_motion`].
    surface_motion: Option<BTreeMap<String, String>>,
}

fn is_base_theme_kind(kind: &ThemeProfileKind) -> bool {
    *kind == ThemeProfileKind::Base
}

fn parse_px_length(value: &str) -> Option<f64> {
    value.trim().strip_suffix("px")?.trim().parse().ok()
}

fn format_px_length(value: f64) -> String {
    let value = if value.abs() < 0.000_001 { 0.0 } else { value };
    let mut number = format!("{value:.4}");
    while number.contains('.') && number.ends_with('0') {
        number.pop();
    }
    if number.ends_with('.') {
        number.pop();
    }
    format!("{number}px")
}

/// Converts an old focus-indicator offset from the box edge (format 1) to a signed distance from
/// the center (format 2 and later); used once by [`migrate_profile_to_current`] for any format 1
/// profile.
fn focus_center_offset_from_legacy(offset: &str, height: &str) -> String {
    match (parse_px_length(offset), parse_px_length(height)) {
        (Some(offset), Some(height)) => format_px_length(-offset - height / 2.0),
        _ => format!("calc(-1 * ({offset}) - .5 * ({height}))"),
    }
}

/// Migrates `profile` from any supported format up to [`FORMAT_VERSION`] in one pass. Idempotent: a
/// profile already at [`FORMAT_VERSION`] is returned unchanged, with no unknown keys and nothing
/// pruned. The returned `Vec<String>` lists every legacy CSS custom-property name the 3→4 step
/// (format 4) could not resolve to a canonical registry id — kept as its own
/// key (`crate::theme_keys::to_ids`) rather than dropped (an unknown key is kept
/// as it is). The returned `usize` is how many keys the format 5 → 6 step pruned as redundant
/// (`strip_redundant_keys`) — applied to
/// every document, base Theme or layer alike, the same reduction `bundled_theme_profiles`'s own
/// tables and `prepare_update`/`prepare_duplicate`/`export_profile`/`prepare_import` already
/// enforce going forward.
///
/// Format 14 removes the 40 `surfaces.*.animation.*` keys: how the popups enter and
/// leave belongs to the Effect Popup motion now. [`migrate_profile`] hands back what they held.
pub(crate) fn migrate_profile_to_current(
    profile: ThemeProfile,
) -> Result<(ThemeProfile, Vec<String>, usize), String> {
    let migrated = migrate_profile(profile)?;
    Ok((migrated.profile, migrated.unknown, migrated.pruned))
}

/// A profile brought up to [`FORMAT_VERSION`], with what the migration found on the way.
pub(crate) struct Migrated {
    pub profile: ThemeProfile,
    /// The CSS names no registry parameter claims (see [`migrate_profile_to_current`]).
    pub unknown: Vec<String>,
    /// How many redundant keys were pruned.
    pub pruned: usize,
    /// What the profile held of the 40 popup motion parameters that left the Theme (format 14), by
    /// canonical id: the log of what was dropped, and what the Effect Popup motion
    /// may carry over (`crate::surface_motion::carry_over`).
    pub surface_motion: BTreeMap<String, String>,
}

/// [`migrate_profile_to_current`], keeping what it removed from the profile.
pub(crate) fn migrate_profile(mut profile: ThemeProfile) -> Result<Migrated, String> {
    if profile.format == FORMAT_VERSION {
        return Ok(Migrated {
            profile,
            unknown: Vec::new(),
            pruned: 0,
            surface_motion: BTreeMap::new(),
        });
    }
    if !(FIRST_SUPPORTED_FORMAT_VERSION..FORMAT_VERSION).contains(&profile.format) {
        return Err(format!(
            "Theme `{}` uses unsupported format {}",
            profile.id, profile.format
        ));
    }
    if profile.format == 1
        && let Some(offset) = profile.values.get("--focus-indicator-offset").cloned()
    {
        let height = profile
            .values
            .get("--focus-indicator-height")
            .map(String::as_str)
            .unwrap_or("4px");
        profile.values.insert(
            "--focus-indicator-offset".to_owned(),
            focus_center_offset_from_legacy(&offset, height),
        );
    }
    let from = profile.format;
    migrate_popup_surface_tokens(&mut profile.values);
    // Only a CSS-name-keyed document (format 3 and older) has keys to translate: from format 4 on they
    // are ids already.
    let mut unknown = Vec::new();
    if from < 4 {
        let (values, unknown_keys) = crate::theme_keys::to_ids(std::mem::take(&mut profile.values));
        profile.values = values;
        unknown = unknown_keys;
    }
    // Format 8: a parameter the registry renamed (the Dock tint moved from
    // `dock.frame.background.*` to `dock.background.color`) keeps its former id as an alias; the
    // document follows it, keys and `{former.id}` references alike. Done before anything judges a
    // value against the registry, which would not know the former key. Format 12 is
    // such a rename only: `bar.chips.*` became the chip of the common base of the modules,
    // `modules.common.chip.*` (and `bar.chips.islands` became `bar.background.islands`); a format 11
    // document needs nothing else. The fold of format 11 below names those colours by their current
    // ids, so an older document is renamed first and folded after. Format 13 is
    // another: the window previews' `dock.preview.*` became `modules.applications.previews.*`, shared
    // by the Bar and the Dock.
    let renamed = crate::theme_keys::rename_former_ids(&mut profile.values);
    if renamed > 0 {
        eprintln!(
            "[loof-core] Theme `{}` migration v{from}->v{FORMAT_VERSION}: {renamed} key(s)              renamed to the current registry ids",
            profile.id
        );
    }
    migrate_use_bar_settings(&loof_registry::Registry, &mut profile.values);
    // Format 10: the Dock padding is one `sides` composition, the legacy `all` shorthand
    // leaves the registry. Its CSS name stays unknown to the registry from now on, so a format 3
    // document's `--dock-pad` is handled here too, and kept out of the loss report.
    if let Some(expanded) = migrate_dock_padding_shorthand(&mut profile) {
        eprintln!(
            "[loof-core] Theme `{}` migration v{from}->v{FORMAT_VERSION}: dock padding shorthand              `{expanded}` expanded to the four sides",
            profile.id
        );
    }
    // Format 18: the radius of the Dock and the border widths and padding of the frames that
    // are set by side or by corner are `compose` nodes of four members. A key that was one is copied
    // onto its members, by id or by CSS name, and its references elsewhere follow it.
    let split = migrate_split_frame_keys(&mut profile);
    if split > 0 {
        eprintln!(
            "[loof-core] Theme `{}` migration v{from}->v{FORMAT_VERSION}: {split} frame key(s)              split into their sides or corners",
            profile.id
        );
    }
    // Format 10: `dock.frame.edge-offset.top` is retired too (no consumer); like the shorthand, its CSS name is
    // not a loss.
    if migrate_dock_edge_offset_top(&mut profile) {
        eprintln!(
            "[loof-core] Theme `{}` migration v{from}->v{FORMAT_VERSION}: retired `{DOCK_EDGE_OFFSET_TOP_ID}` dropped",
            profile.id
        );
    }
    // Format 13: the previews' background is retired, the Flyout of the Theme draws it.
    if migrate_preview_background(&mut profile) {
        eprintln!(
            "[loof-core] Theme `{}` migration v{from}->v{FORMAT_VERSION}: retired `{PREVIEW_BACKGROUND_ID}` dropped",
            profile.id
        );
    }
    // Format 15: the Flyout's "Shadow room" never reached a placement or a drawing, it goes.
    if migrate_flyout_outer_gap(&mut profile) {
        eprintln!(
            "[loof-core] Theme `{}` migration v{from}->v{FORMAT_VERSION}: retired `{FLYOUT_OUTER_GAP_ID}` dropped",
            profile.id
        );
    }
    // Format 14: how the popups enter and leave is the Effect Popup motion's, the
    // 40 parameters of the Theme go. What a Theme customised in them is carried over, by the library
    // that opens the Effects too (`ThemeLibrary::take_surface_motion`).
    let surface_motion = crate::surface_motion::take_retired(&mut profile.values);
    if !surface_motion.is_empty() {
        eprintln!(
            "[loof-core] Theme `{}` migration v{from}->v{FORMAT_VERSION}: {} popup motion key(s) \
             dropped, they are the Effect Popup motion's now",
            profile.id,
            surface_motion.len()
        );
    }
    let retired_css: BTreeSet<String> = crate::surface_motion::retired_keys()
        .into_iter()
        .map(|(_, css)| css)
        .collect();
    unknown.retain(|name| {
        name != DOCK_PADDING_SHORTHAND_CSS
            && name != DOCK_EDGE_OFFSET_TOP_CSS
            && name != PREVIEW_BACKGROUND_CSS
            && name != FLYOUT_OUTER_GAP_CSS
            && !SPLIT_FRAME_KEYS
                .iter()
                .any(|key| key.css == Some(name.as_str()))
            && !retired_css.contains(name)
            && !crate::theme_retired::is_retired_css(name)
    });
    let mut pruned = 0;
    if from < 6 {
        let before = profile.values.len();
        profile.values = strip_redundant_keys(std::mem::take(&mut profile.values));
        pruned = before - profile.values.len();
    }
    // Format 7: a `var(--alias)` the old CSS left in a value becomes the canonical
    // reference the editor reads (`{palette.plane.bg}` → « ↖ Palette · Background »). An alias the
    // registry does not know stays as written and joins the loss report.
    unknown.extend(
        crate::theme_keys::canonicalize_values(&mut profile.values)
            .into_iter()
            .map(|entry| format!("value {entry}")),
    );
    // Format 11: the alpha belongs to the colour, the opacity to the layer. A removed
    // opacity is folded into its colour, and the opacity of a layer into its tint, so the Theme
    // renders as before. Only a document older than 11 is folded: a format 11 document already
    // carries its alpha in its colours, and folding twice would fade them twice.
    let journal = if from < 11 {
        crate::theme_alpha::fold_alpha_into_colors(
            &mut profile.values,
            profile.kind == ThemeProfileKind::Layer,
            &mut unknown,
        )
    } else {
        Vec::new()
    };
    // Format 16: the layer opacity leaves the Theme. The effective layer opacity of
    // every object is folded into its tint, its grain and its highlight, so the Theme renders as
    // before. Only a document older than 16 is folded, once.
    let mut journal = journal;
    if from < 16 {
        journal.extend(crate::theme_layer_opacity::fold_layer_opacity(
            &mut profile.values,
            profile.kind == ThemeProfileKind::Layer,
            &mut unknown,
        ));
    }
    // Format 17: the icon treatment belongs to the object first. What a Theme set for the
    // Applications of the Bar, of the Dock or of both becomes the treatment of that object, which
    // the Tray and Active window followed already through Applications: the Theme renders as before.
    if from < 17 {
        let moved = migrate_icon_treatment_to_objects(&mut profile.values);
        if moved > 0 {
            journal.push(format!(
                "{moved} icon treatment value(s) moved from Applications to the Bar and the Dock"
            ));
        }
    }
    for line in &journal {
        eprintln!(
            "[loof-core] Theme `{}` migration v{from}->v{FORMAT_VERSION}: {line}",
            profile.id
        );
    }
    // Format 19: the 40 parameters nothing read any more leave the registry, and their keys
    // the document. After every fold above, which may still have written one of them.
    let retired = crate::theme_retired::take_retired(&mut profile.values);
    if retired > 0 {
        eprintln!(
            "[loof-core] Theme `{}` migration v{from}->v{FORMAT_VERSION}: {retired} key(s) nothing              reads any more dropped",
            profile.id
        );
    }
    // Format 20 only widens what a Theme may hold (`effects.*`): nothing to rewrite.
    // Format 21: what a Theme of format 20 holds of Popup motion is its version 2's, converted
    // to the score of version 3 so that its popups play as they did. Only a document older than 21:
    // version 3 has parameters of the same name and another meaning (`rotation` is a switch).
    if from < 21 {
        let converted = crate::effects::upgrade_theme_surface_motion_v2(&mut profile.values);
        if converted > 0 {
            eprintln!(
                "[loof-core] Theme `{}` migration v{from}->v{FORMAT_VERSION}: {converted} Popup motion setting(s) of version 2 converted to version 3",
                profile.id
            );
        }
    }
    // Format 23: the border of the Bar follows the Theme's; a Theme that left it to its former
    // defaults renders as before with them written. Not a layer: it composes over a base.
    if from < 23 && profile.kind == ThemeProfileKind::Base {
        let frozen = crate::theme_bar_border::freeze_former_defaults(&mut profile.values);
        if frozen > 0 {
            eprintln!(
                "[loof-core] Theme `{}` migration v{from}->v{FORMAT_VERSION}: {frozen} setting(s) of the Bar's border written, it follows the Theme's otherwise",
                profile.id
            );
        }
    }
    profile.format = FORMAT_VERSION;
    Ok(Migrated {
        profile,
        unknown,
        pruned,
        surface_motion,
    })
}

/// Resolves `id`'s effective value against `values` (a sparse Theme overrides map): the map's own
/// entry when present, else the registry's declared default, following one level of a pure
/// `{other.id}` alias reference recursively — every `modules.applications.icons.*` alias chain is
/// exactly this shape, so this stays deliberately narrower than a general `{id}`-inside-literal-
/// text substitution (`settings.rs`'s `substitute_registry_default_as_var` handles that case, for
/// a different purpose — producing `var()` text, not a final literal).
fn resolve_registry_id(
    registry: &loof_registry::Registry,
    values: &BTreeMap<String, String>,
    id: &str,
) -> String {
    if let Some(value) = values.get(id) {
        return value.clone();
    }
    let Some(param) = registry.param(id) else {
        return String::new();
    };
    match param
        .default
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
    {
        Some(target_id) => resolve_registry_id(registry, values, target_id),
        None => param.default.to_owned(),
    }
}

/// Format 4 → 5: retires `dock.modules.applications.icons.use-bar-settings` — the Dock's
/// application-icon treatment is real registry inheritance from the common
/// `modules.applications.icons.*` node now (both the Bar's and the Dock's own params already
/// default to it), not a runtime toggle the GPUI host reads. A Theme/layer that had the link
/// enabled rendered the Dock with the Bar's ACTUAL resolved icon treatment, ignoring whatever the
/// Dock's own tokens stored — to keep that rendering identical after the toggle disappears, the
/// Bar's currently-resolved values are promoted onto the common node and any Dock-specific
/// override of the same 7 fields is dropped, so the Dock purely inherits what the Bar was already
/// showing. A disabled link (or its absent default) needs no value change at all: the Dock was
/// already reading its own tokens, which already default to the common — only the retired key
/// itself is removed.
fn migrate_use_bar_settings(
    registry: &loof_registry::Registry,
    values: &mut BTreeMap<String, String>,
) {
    const LINK_ID: &str = "dock.modules.applications.icons.use-bar-settings";
    const FIELDS: [&str; 7] = [
        "enabled",
        "tint-color",
        "tint",
        "saturation",
        "brightness",
        "contrast",
        "grayscale",
    ];
    let linked = values
        .remove(LINK_ID)
        .is_some_and(|raw| raw.trim() == "1" || raw.trim().eq_ignore_ascii_case("true"));
    if !linked {
        return;
    }
    for field in FIELDS {
        let bar_id = format!("bar.modules.applications.icons.{field}");
        let common_id = format!("modules.applications.icons.{field}");
        let dock_id = format!("dock.modules.applications.icons.{field}");
        let bar_resolved = resolve_registry_id(registry, values, &bar_id);
        if !bar_resolved.is_empty() {
            values.insert(common_id, bar_resolved);
        }
        values.remove(&dock_id);
    }
}

/// The settings of an icon treatment, as `(the key under a module, the key under an object)`:
/// `icons.tint` of `modules.applications` is `app-icons.tint` of `bar`.
const ICON_TREATMENT_KEYS: [(&str, &str); 8] = [
    ("icons.enabled", "app-icons.enabled"),
    ("icons.tint-color", "app-icons.tint-color"),
    ("icons.tint", "app-icons.tint"),
    ("icons.saturation", "app-icons.saturation"),
    ("icons.brightness", "app-icons.brightness"),
    ("icons.contrast", "app-icons.contrast"),
    ("icons.grayscale", "app-icons.grayscale"),
    (
        "adaptive-icon-contrast.enabled",
        "adaptive-icon-contrast.enabled",
    ),
];

/// Format 17: the icon treatment of Applications, which the Bar also applied to its Tray and
/// Active window and the Dock to its Tray, becomes the treatment of each object
/// (`bar.app-icons.*`, `dock.app-icons.*`). For each object, the value of its Applications wins
/// over the value common to both, a link to that common value is read through, and the keys of
/// Applications go: Applications follows its object again, so nothing changes on screen. Returns
/// how many object values were written.
pub(crate) fn migrate_icon_treatment_to_objects(values: &mut BTreeMap<String, String>) -> usize {
    let mut moved = 0;
    for (module_key, object_key) in ICON_TREATMENT_KEYS {
        let root = format!("modules.applications.{module_key}");
        let link = format!("{{{root}}}");
        let common = values.get(&root).cloned();
        for object in ["bar", "dock"] {
            let own = values.remove(&format!("{object}.modules.applications.{module_key}"));
            let value = match own {
                Some(raw) if raw.trim() == link => common.clone(),
                Some(raw) => Some(raw),
                None => common.clone(),
            };
            let target = format!("{object}.{object_key}");
            if let Some(value) = value
                && !values.contains_key(&target)
            {
                values.insert(target, value);
                moved += 1;
            }
        }
        values.remove(&root);
    }
    moved
}

/// Former id and CSS name of `dock.frame.edge-offset.top` (an orphan the host never read, the Dock
/// reads `edge-offset.bottom` for every edge).
const DOCK_EDGE_OFFSET_TOP_ID: &str = "dock.frame.edge-offset.top";
const DOCK_EDGE_OFFSET_TOP_CSS: &str = "--dock-top";

/// Format 10: the key (and its CSS name) of the retired `dock.frame.edge-offset.top` is dropped, whatever
/// it held. Returns whether something was removed.
fn migrate_dock_edge_offset_top(profile: &mut ThemeProfile) -> bool {
    let id = profile.values.remove(DOCK_EDGE_OFFSET_TOP_ID).is_some();
    let css = profile.values.remove(DOCK_EDGE_OFFSET_TOP_CSS).is_some();
    id || css
}

const PREVIEW_BACKGROUND_ID: &str = "dock.preview.background";
const PREVIEW_BACKGROUND_CSS: &str = "--preview-bg";

/// Format 13: the key (and its CSS name) of the retired `dock.preview.background` is
/// dropped, whatever it held: the previews are a popup on the Flyout of the Theme, which draws their
/// background. Returns whether something was removed.
fn migrate_preview_background(profile: &mut ThemeProfile) -> bool {
    let id = profile.values.remove(PREVIEW_BACKGROUND_ID).is_some();
    let css = profile.values.remove(PREVIEW_BACKGROUND_CSS).is_some();
    id || css
}

const FLYOUT_OUTER_GAP_ID: &str = "surfaces.flyout.geometry.outer-gap";
const FLYOUT_OUTER_GAP_CSS: &str = "--flyout-outer-gap";

/// Format 15: the key (and its CSS name) of the retired `surfaces.flyout.geometry.outer-gap`
/// is dropped, whatever it held: no placement and no drawing ever read it. Returns whether
/// something was removed.
fn migrate_flyout_outer_gap(profile: &mut ThemeProfile) -> bool {
    let id = profile.values.remove(FLYOUT_OUTER_GAP_ID).is_some();
    let css = profile.values.remove(FLYOUT_OUTER_GAP_CSS).is_some();
    id || css
}

/// A key that format 18 split into the four sides or the four corners of its frame: the
/// key left the registry, with its CSS name, and its four members took its place.
pub(crate) struct SplitFrameKey {
    /// The id of the key that no longer exists.
    pub id: &'static str,
    /// The CSS name the key answered to, when it had one.
    pub css: Option<&'static str>,
    /// Whether the members are corners (top left, top right, bottom right, bottom left) rather than
    /// sides (top, right, bottom, left).
    pub corners: bool,
    pub members: [&'static str; 4],
}

/// The eight keys format 18 split.
pub(crate) const SPLIT_FRAME_KEYS: [SplitFrameKey; 8] = [
    SplitFrameKey {
        id: "dock.frame.radius",
        css: Some("--dock-frame-radius"),
        corners: true,
        members: [
            "dock.frame.radius.top-left",
            "dock.frame.radius.top-right",
            "dock.frame.radius.bottom-right",
            "dock.frame.radius.bottom-left",
        ],
    },
    SplitFrameKey {
        id: "dock.frame.border.width",
        css: Some("--dock-frame-border-width"),
        corners: false,
        members: [
            "dock.frame.border.width.top",
            "dock.frame.border.width.right",
            "dock.frame.border.width.bottom",
            "dock.frame.border.width.left",
        ],
    },
    SplitFrameKey {
        id: "launcher.frame.padding",
        css: None,
        corners: false,
        members: [
            "launcher.frame.padding.top",
            "launcher.frame.padding.right",
            "launcher.frame.padding.bottom",
            "launcher.frame.padding.left",
        ],
    },
    SplitFrameKey {
        id: "launcher.frame.border.width",
        css: None,
        corners: false,
        members: [
            "launcher.frame.border.width.top",
            "launcher.frame.border.width.right",
            "launcher.frame.border.width.bottom",
            "launcher.frame.border.width.left",
        ],
    },
    SplitFrameKey {
        id: "surfaces.common.frame.border.width",
        css: Some("--popup-surface-frame-border-width"),
        corners: false,
        members: [
            "surfaces.common.frame.border.width.top",
            "surfaces.common.frame.border.width.right",
            "surfaces.common.frame.border.width.bottom",
            "surfaces.common.frame.border.width.left",
        ],
    },
    SplitFrameKey {
        id: "surfaces.flyout.frame.border.width",
        css: Some("--flyout-border-width"),
        corners: false,
        members: [
            "surfaces.flyout.frame.border.width.top",
            "surfaces.flyout.frame.border.width.right",
            "surfaces.flyout.frame.border.width.bottom",
            "surfaces.flyout.frame.border.width.left",
        ],
    },
    SplitFrameKey {
        id: "surfaces.panel.frame.border.width",
        css: Some("--panel-border-width"),
        corners: false,
        members: [
            "surfaces.panel.frame.border.width.top",
            "surfaces.panel.frame.border.width.right",
            "surfaces.panel.frame.border.width.bottom",
            "surfaces.panel.frame.border.width.left",
        ],
    },
    SplitFrameKey {
        id: "surfaces.overlay.frame.border.width",
        css: Some("--overlay-border-width"),
        corners: false,
        members: [
            "surfaces.overlay.frame.border.width.top",
            "surfaces.overlay.frame.border.width.right",
            "surfaces.overlay.frame.border.width.bottom",
            "surfaces.overlay.frame.border.width.left",
        ],
    },
];

/// Rewrites each occurrence of the CSS name `from` in `value` (`var(--flyout-border-width)`) into
/// `to`, never inside a longer name (`--flyout-border-width-extra`).
fn replace_css_name(value: &mut String, from: &str, to: &str) {
    if !value.contains(from) {
        return;
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value.as_str();
    while let Some(at) = rest.find(from) {
        let after = &rest[at + from.len()..];
        let whole = after
            .chars()
            .next()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        out.push_str(&rest[..at]);
        out.push_str(if whole { to } else { from });
        rest = after;
    }
    out.push_str(rest);
    *value = out;
}

/// Format 17 → 18: the eight keys of [`SPLIT_FRAME_KEYS`] are `compose` nodes of four
/// members, like the padding of the Dock (format 10). A Theme that wrote one gets its value copied
/// onto the four members, and the key (and its CSS name, in a document of format 3 or older) goes.
/// A base Theme does not write a member that equals the registry default, like every other
/// redundant key; a layer keeps all four, since it composes over a base that may differ.
///
/// A reference to a split key inside another value (`{surfaces.flyout.frame.border.width}`) is
/// rewritten to the first member of that key. In a value copied onto a member, it is rewritten to
/// the member of the same name when the two keys compose the same way (so that `launcher` still
/// follows the same side of the Flyout), and to the first member otherwise. Returns how many keys
/// were split.
fn migrate_split_frame_keys(profile: &mut ThemeProfile) -> usize {
    let registry = loof_registry::Registry;
    // `var(--former-name)` becomes `var(--name-of-the-member)`, the member `member_of` picks.
    let rewrite_css = |value: &mut String, member_of: &dyn Fn(&SplitFrameKey) -> &'static str| {
        for key in &SPLIT_FRAME_KEYS {
            let to = registry
                .param(member_of(key))
                .and_then(|param| param.aliases.first().copied());
            if let (Some(from), Some(to)) = (key.css, to) {
                replace_css_name(value, from, to);
            }
        }
    };
    let mut taken: Vec<(&SplitFrameKey, String)> = Vec::new();
    for key in &SPLIT_FRAME_KEYS {
        let by_id = profile.values.remove(key.id);
        let by_css = key.css.and_then(|css| profile.values.remove(css));
        if let Some(raw) = by_id.or(by_css) {
            taken.push((key, raw));
        }
    }
    let first: BTreeMap<&str, &str> = SPLIT_FRAME_KEYS
        .iter()
        .map(|key| (key.id, key.members[0]))
        .collect();
    for value in profile.values.values_mut() {
        if let Some(rewritten) = crate::theme_keys::rename_references(value, &first) {
            *value = rewritten;
        }
        rewrite_css(value, &|key| key.members[0]);
    }
    for (key, raw) in &taken {
        for (index, member) in key.members.iter().enumerate() {
            // The member of the same name in a key that composes the same way, the first otherwise.
            let member_of = |other: &SplitFrameKey| {
                if other.corners == key.corners {
                    other.members[index]
                } else {
                    other.members[0]
                }
            };
            let same_name: BTreeMap<&str, &str> = SPLIT_FRAME_KEYS
                .iter()
                .map(|other| (other.id, member_of(other)))
                .collect();
            let mut value = crate::theme_keys::rename_references(raw, &same_name)
                .unwrap_or_else(|| raw.clone());
            rewrite_css(&mut value, &member_of);
            let is_default = registry
                .param(member)
                .is_some_and(|param| param.default == value);
            if profile.kind == ThemeProfileKind::Base && is_default {
                profile.values.remove(*member);
            } else {
                profile.values.insert((*member).to_owned(), value);
            }
        }
    }
    taken.len()
}

/// Former id and CSS name of the Dock padding shorthand (the parameter is gone).
const DOCK_PADDING_SHORTHAND_ID: &str = "dock.frame.padding.all";
const DOCK_PADDING_SHORTHAND_CSS: &str = "--dock-pad";

/// Format 9 → 10: `dock.frame.padding.all` is retired, `dock.frame.padding` is a `sides`
/// composition. The shorthand was documented as overriding the four sides when set, so a Theme that
/// carried it gets its value expanded onto `top`, `right`, `bottom` and `left` (CSS order, one to
/// four values), replacing any side it held. A base Theme drops a side that equals the registry
/// default, like every other redundant key; a layer keeps all four, since it composes over a base
/// that may differ. A value that is not a usable shorthand (`unset`, a `calc()`) is removed, except
/// from a layer it would leave empty, which keeps it as an inert unknown key rather than failing
/// validation. Returns the shorthand's text when it was expanded.
fn migrate_dock_padding_shorthand(profile: &mut ThemeProfile) -> Option<String> {
    let id = profile.values.remove(DOCK_PADDING_SHORTHAND_ID);
    let css = profile.values.remove(DOCK_PADDING_SHORTHAND_CSS);
    let (key, raw) = match (id, css) {
        (Some(raw), _) => (DOCK_PADDING_SHORTHAND_ID, raw),
        (None, Some(raw)) => (DOCK_PADDING_SHORTHAND_CSS, raw),
        (None, None) => return None,
    };
    let Some(sides) = expand_box_shorthand(&raw) else {
        if profile.kind == ThemeProfileKind::Layer && profile.values.is_empty() {
            profile.values.insert(key.to_owned(), raw);
        }
        return None;
    };
    let registry = loof_registry::Registry;
    for (side, value) in ["top", "right", "bottom", "left"].into_iter().zip(sides) {
        let id = format!("dock.frame.padding.{side}");
        let is_default = registry
            .param(&id)
            .is_some_and(|param| param.default == value);
        if profile.kind == ThemeProfileKind::Base && is_default {
            profile.values.remove(&id);
        } else {
            profile.values.insert(id, value);
        }
    }
    Some(raw)
}

/// The four values `top right bottom left` of a CSS box shorthand of one to four space-separated
/// values (`4px`, `4px 12px`, `4px 12px 6px`, `4px 12px 6px 8px`). `None` for a CSS-wide keyword,
/// an empty value, a function call or more than four values.
fn expand_box_shorthand(raw: &str) -> Option<[String; 4]> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.is_empty()
        || parts.len() > 4
        || parts.iter().any(|part| {
            part.contains(['(', ')'])
                || ["unset", "initial", "inherit", "revert"]
                    .contains(&part.to_ascii_lowercase().as_str())
        })
    {
        return None;
    }
    let [top, right, bottom, left] = match parts[..] {
        [all] => [all, all, all, all],
        [vertical, horizontal] => [vertical, horizontal, vertical, horizontal],
        [top, horizontal, bottom] => [top, horizontal, bottom, horizontal],
        [top, right, bottom, left] => [top, right, bottom, left],
        _ => return None,
    };
    Some([top, right, bottom, left].map(str::to_owned))
}

fn migrate_popup_surface_tokens(values: &mut BTreeMap<String, String>) -> bool {
    const LEGACY_PREFIX: &str = "--presentation-";
    const CANONICAL_PREFIX: &str = "--popup-surface-";
    let mut migrated = false;
    let legacy_names = values
        .keys()
        .filter(|name| name.starts_with(LEGACY_PREFIX))
        .cloned()
        .collect::<Vec<_>>();
    for legacy_name in legacy_names {
        let Some(value) = values.remove(&legacy_name) else {
            continue;
        };
        let canonical_name = legacy_name.replacen(LEGACY_PREFIX, CANONICAL_PREFIX, 1);
        values.entry(canonical_name).or_insert(value);
        migrated = true;
    }
    for value in values.values_mut() {
        if value.contains(LEGACY_PREFIX) {
            *value = value.replace(LEGACY_PREFIX, CANONICAL_PREFIX);
            migrated = true;
        }
    }
    migrated
}

/// Writes the dated "loss report" for a v3→v4 library migration ,
/// extended to the profile-key rename: one section
/// per migrated Theme that had at least one legacy CSS custom-property name without a known
/// registry alias, listing every such name (kept as its own key, never dropped). A no-op when
/// `entries` is empty — most migrations produce none, since every token the 8 bundled Themes and
/// the shipped `.gloof-theme` layers ever used has a registry alias.
fn write_migration_report(root: &Path, entries: &[(String, Vec<String>)]) -> Result<(), String> {
    if entries.is_empty() {
        return Ok(());
    }
    // No date/time dependency in this crate: a Unix timestamp both dates the report (visible in
    // its heading) and keeps repeated migrations — a rare event — from overwriting one another.
    let unix_seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let mut body = format!(
        "# Theme format migration v3 → v4 (Unix timestamp {unix_seconds})\n\n\
         Each Theme key becomes a canonical registry identifier. \
         The CSS names below have no known alias and were kept as they are in the migrated \
         document. They no longer affect rendering. An entry such as \
         `value <id>: --name` is a `var(--name)` left in the value of `<id>` (format 7, \
         ) the alias does not exist in the registry, so the value is kept \
         as it is.\n\n"
    );
    for (id, names) in entries {
        body.push_str(&format!("## Theme `{id}`\n\n"));
        for name in names {
            body.push_str(&format!("- `{name}`\n"));
        }
        body.push('\n');
    }
    let path = root.join(format!("migration-v3-to-v4-report-{unix_seconds}.md"));
    eprintln!(
        "[loof-core] Theme library migration v3->v4: {} Theme(s) with unresolved CSS names, report at `{}`",
        entries.len(),
        path.display()
    );
    config::write_atomic(&path, &body).map_err(|error| {
        format!(
            "Theme migration report `{}` failed: {error}",
            path.display()
        )
    })
}

impl ThemeLibrary {
    /// `seed_values` is already id-keyed (format 4): the caller (`settings.rs`) is
    /// the one CSS-name boundary left, and translates before calling in.
    pub(crate) fn open_or_seed(
        root: PathBuf,
        seed_values: BTreeMap<String, String>,
    ) -> Result<Self, String> {
        Self::open_or_seed_shipping(root, seed_values, shipped_documents())
    }

    /// [`Self::open_or_seed`] for the documents `shipped` (the ones this build of gloof ships): a
    /// test hands it another version of them to see what an update does, without changing the
    /// binary.
    pub(crate) fn open_or_seed_shipping(
        root: PathBuf,
        seed_values: BTreeMap<String, String>,
        shipped: Vec<ThemeProfile>,
    ) -> Result<Self, String> {
        fs::create_dir_all(&root)
            .map_err(|error| format!("Theme library directory unavailable: {error}"))?;
        let state_path = root.join(STATE_FILE);
        if !state_path.exists() {
            // Seeding this library is a *migration* of pre-existing Appearance settings, not a
            // routine first run. `strip_redundant_keys` keeps only what actually departs from the
            // registry's own defaults, so an installation with nothing to carry over yields an
            // empty map. Seeding "My theme" from it anyway produced, on a fresh install, a
            // duplicate of the factory Theme that shadowed `Gloof` and could not be deleted — a
            // Theme is undeletable while it is active. Nothing to migrate therefore means:
            // activate the bundled base Theme.
            let migrated = strip_redundant_keys(seed_values.clone());
            let profile = if migrated.is_empty() {
                shipped
                    .iter()
                    .find(|profile| profile.id == BASE_THEME_ID)
                    .cloned()
                    .ok_or_else(|| "bundled base Theme is missing".to_owned())?
            } else {
                ThemeProfile {
                    format: FORMAT_VERSION,
                    id: "my-theme".to_owned(),
                    name: "My theme".to_owned(),
                    version: "1.0.0".to_owned(),
                    kind: ThemeProfileKind::Base,
                    author: None,
                    description: Some(
                        "Theme created from your current Appearance settings.".to_owned(),
                    ),
                    provenance: Some(ThemeProvenance {
                        source: "migration".to_owned(),
                        item: None,
                    }),
                    values: migrated,
                }
            };
            validate_profile(&profile)?;
            let profile_body = serialize(&profile)?;
            config::write_atomic(&profile_path(&root, &profile.id), &profile_body)
                .map_err(|error| format!("initial Theme profile write failed: {error}"))?;
            let state = ThemeLibraryState::new(
                profile.id.clone(),
                Vec::new(),
                LayerTargets::new(),
                BTreeSet::new(),
            );
            let state_body = serialize(&state)?;
            if let Err(error) = config::write_atomic(&state_path, &state_body) {
                let _ = fs::remove_file(profile_path(&root, &profile.id));
                return Err(format!("initial Theme library state write failed: {error}"));
            }
        }

        let state_body = fs::read_to_string(&state_path)
            .map_err(|error| format!("Theme library state unavailable: {error}"))?;
        let mut state: ThemeLibraryState = toml::from_str(&state_body)
            .map_err(|error| format!("Theme library state is invalid: {error}"))?;
        if !(FIRST_SUPPORTED_FORMAT_VERSION..=FORMAT_VERSION).contains(&state.format) {
            return Err(format!(
                "Theme library format {} is newer than supported format {FORMAT_VERSION}",
                state.format
            ));
        }
        // What each migrated profile held of the popup motion that left the Theme (format 14).
        let mut surface_motion = BTreeMap::new();
        if state.format < FORMAT_VERSION {
            let mut migration_report = Vec::new();
            for entry in fs::read_dir(&root)
                .map_err(|error| format!("Theme library cannot be listed: {error}"))?
            {
                let entry =
                    entry.map_err(|error| format!("Theme library entry failed: {error}"))?;
                let path = entry.path();
                if !entry
                    .file_type()
                    .map_err(|error| format!("Theme library entry type failed: {error}"))?
                    .is_file()
                    || path.file_name().and_then(|value| value.to_str()) == Some(STATE_FILE)
                    || path.extension().and_then(|value| value.to_str()) != Some(PROFILE_EXTENSION)
                    || entry.file_name().to_string_lossy().starts_with('.')
                {
                    continue;
                }
                let profile = match read_body(&path).and_then(|body| parse_profile(&path, &body)) {
                    Ok(profile) => profile,
                    Err(Unreadable::Transient(error)) => return Err(error),
                    Err(Unreadable::Damaged(error)) => {
                        set_aside_if_inactive(&path, &state, error)?;
                        continue;
                    }
                };
                if profile.format == FORMAT_VERSION {
                    continue;
                }
                let previous_format = profile.format;
                let Migrated {
                    profile,
                    unknown,
                    pruned,
                    surface_motion: removed,
                } = migrate_profile(profile)?;
                if !removed.is_empty() {
                    surface_motion.insert(profile.id.clone(), removed);
                }
                if !unknown.is_empty() {
                    eprintln!(
                        "[loof-core] Theme `{}` migration v{previous_format}->v{FORMAT_VERSION}: \
                         {} CSS name(s) without a registry alias, kept as-is",
                        profile.id,
                        unknown.len()
                    );
                    migration_report.push((profile.id.clone(), unknown));
                }
                if pruned > 0 {
                    eprintln!(
                        "[loof-core] Theme `{}` migration v{previous_format}->v{FORMAT_VERSION}: \
                         {pruned} redundant key(s) removed (already equal to their \
                         inherited/default value)",
                        profile.id
                    );
                }
                let backup = path.with_extension(format!("toml.v{previous_format}.bak"));
                if !backup.exists() {
                    fs::copy(&path, &backup).map_err(|error| {
                        format!(
                            "Theme profile backup `{}` failed: {error}",
                            backup.display()
                        )
                    })?;
                }
                config::write_atomic(&path, &serialize(&profile)?).map_err(|error| {
                    format!(
                        "Theme profile `{}` migration failed: {error}",
                        path.display()
                    )
                })?;
            }
            write_migration_report(&root, &migration_report)?;
            let previous_format = state.format;
            let backup = state_path.with_extension(format!("toml.v{previous_format}.bak"));
            if !backup.exists() {
                fs::copy(&state_path, &backup).map_err(|error| {
                    format!(
                        "Theme library state backup `{}` failed: {error}",
                        backup.display()
                    )
                })?;
            }
            state.format = FORMAT_VERSION;
            config::write_atomic(&state_path, &serialize(&state)?)
                .map_err(|error| format!("Theme library state migration failed: {error}"))?;
        }
        let mut themes = BTreeMap::new();
        for entry in fs::read_dir(&root)
            .map_err(|error| format!("Theme library cannot be listed: {error}"))?
        {
            let entry = entry.map_err(|error| format!("Theme library entry failed: {error}"))?;
            let path = entry.path();
            if !entry
                .file_type()
                .map_err(|error| format!("Theme library entry type failed: {error}"))?
                .is_file()
                || path.file_name().and_then(|value| value.to_str()) == Some(STATE_FILE)
                || path.extension().and_then(|value| value.to_str()) != Some(PROFILE_EXTENSION)
                || entry.file_name().to_string_lossy().starts_with('.')
            {
                continue;
            }
            let (body, profile) = match read_profile(&root, &path) {
                Ok(read) => read,
                Err(Unreadable::Transient(error)) => return Err(error),
                Err(Unreadable::Damaged(error)) => {
                    set_aside_if_inactive(&path, &state, error)?;
                    continue;
                }
            };
            if profile.id != BASE_THEME_ID
                && state.dismissed_bundled.contains(&profile.id)
                && profile
                    .provenance
                    .as_ref()
                    .is_some_and(|provenance| provenance.source == "bundled")
            {
                fs::remove_file(&path).map_err(|error| {
                    format!(
                        "dismissed bundled Theme `{}` could not be removed: {error}",
                        profile.id
                    )
                })?;
                continue;
            }
            // A layer gloof no longer ships, untouched and inactive: it leaves the library.
            if is_retired_shipped_layer(&profile) && !state.active_layers.contains(&profile.id) {
                fs::remove_file(&path).map_err(|error| {
                    format!(
                        "retired bundled layer `{}` could not be removed: {error}",
                        profile.id
                    )
                })?;
                continue;
            }
            if themes
                .insert(
                    profile.id.clone(),
                    StoredTheme {
                        revision: revision(body.as_bytes()),
                        profile,
                        body,
                    },
                )
                .is_some()
            {
                return Err("duplicate Theme id".to_owned());
            }
        }
        if !themes.contains_key(&state.active_theme) {
            return Err(format!(
                "active Theme `{}` does not exist",
                state.active_theme
            ));
        }
        if themes
            .get(&state.active_theme)
            .is_some_and(|stored| stored.profile.kind != ThemeProfileKind::Base)
        {
            return Err(format!(
                "active Theme `{}` is a layer, not a base Theme",
                state.active_theme
            ));
        }
        let mut seen_layers = BTreeSet::new();
        for id in &state.active_layers {
            let Some(stored) = themes.get(id) else {
                return Err(format!("active Theme layer `{id}` does not exist"));
            };
            if stored.profile.kind != ThemeProfileKind::Layer {
                return Err(format!("active Theme layer `{id}` is not a layer"));
            }
            if !seen_layers.insert(id) {
                return Err(format!("Theme layer `{id}` is active more than once"));
            }
        }
        // An entry of the table that names no layer, or no target, is stale (a layer deleted by hand,
        // a list emptied): it is dropped from memory and goes with the next write of the state. It
        // never makes the library unreadable.
        state.layer_targets = normalized_targets(&state.layer_targets);
        state.layer_targets.retain(|id, _| {
            themes
                .get(id)
                .is_some_and(|stored| stored.profile.kind == ThemeProfileKind::Layer)
        });
        let bundled_originals: BTreeMap<String, ThemeProfile> = shipped
            .iter()
            .cloned()
            .map(|profile| (profile.id.clone(), profile))
            .collect();
        // The description `gloof` had while it was protected no longer tells the truth. It is the only
        // thing ever rewritten in a stored `gloof`, once, and only if it is still that very sentence.
        if let Some(stored) = themes.get_mut(BASE_THEME_ID)
            && stored.profile.description.as_deref() == Some(OLD_GLOOF_DESCRIPTION)
        {
            stored.profile.description = Some(GLOOF_DESCRIPTION.to_owned());
            let body = serialize(&stored.profile)?;
            config::write_atomic(&profile_path(&root, BASE_THEME_ID), &body)
                .map_err(|error| format!("`gloof` description update failed: {error}"))?;
            stored.revision = revision(body.as_bytes());
            stored.body = body;
        }
        // `gloof` is installed when it is missing and never rewritten: it is the user's to edit like
        // any other Theme. A new version of it is an update like the others.
        for profile in shipped {
            if state.dismissed_bundled.contains(&profile.id) && profile.id != BASE_THEME_ID {
                continue;
            }
            if themes.contains_key(&profile.id) {
                continue;
            }
            validate_profile(&profile)?;
            let body = serialize(&profile)?;
            config::write_atomic(&profile_path(&root, &profile.id), &body).map_err(|error| {
                format!(
                    "bundled Theme `{}` installation failed: {error}",
                    profile.id
                )
            })?;
            themes.insert(
                profile.id.clone(),
                StoredTheme {
                    revision: revision(body.as_bytes()),
                    profile,
                    body,
                },
            );
        }
        // The motion the active Theme had: the base Theme's, then each active layer over it.
        let carried = std::iter::once(&state.active_theme)
            .chain(&state.active_layers)
            .filter_map(|id| surface_motion.remove(id))
            .fold(
                BTreeMap::new(),
                |mut composed: BTreeMap<String, String>, removed| {
                    composed.extend(removed);
                    composed
                },
            );
        let surface_motion = (!carried.is_empty()).then_some(carried);
        let references = settle_references(&root, &themes, &bundled_originals);
        Ok(Self {
            root,
            state,
            themes,
            bundled_originals,
            references,
            surface_motion,
        })
    }

    /// What the active Theme (base and layers) had set of how the popups enter and leave when this
    /// library migrated to format 14, by canonical id, once: the Effects take it over
    /// (`crate::surface_motion::carry_over`). `None` when nothing migrated, or it set nothing.
    pub(crate) fn take_surface_motion(&mut self) -> Option<BTreeMap<String, String>> {
        self.surface_motion.take()
    }

    pub(crate) fn active_id(&self) -> &str {
        &self.state.active_theme
    }

    pub(crate) fn active_layer_ids(&self) -> &[String] {
        &self.state.active_layers
    }

    /// Where the targeted layers apply. A layer that is not in the table applies
    /// everywhere; an active layer keeps its entry when it is turned off.
    pub(crate) fn layer_targets(&self) -> &LayerTargets {
        &self.state.layer_targets
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.themes.contains_key(id)
    }

    /// The document gloof ships under `id` (a preset or a layer), as shipped: a Setup refers to it
    /// by id instead of embedding it, as long as the installed one is still that document.
    pub(crate) fn bundled_original(&self, id: &str) -> Option<&ThemeProfile> {
        self.bundled_originals.get(id)
    }

    /// The one Theme that is never deleted: there is always a Theme to fall back on. It
    /// is the user's to edit like any other, and keeps its name.
    pub(crate) fn is_undeletable(&self, id: &str) -> bool {
        id == BASE_THEME_ID && self.themes.contains_key(id)
    }

    pub(crate) fn is_layer(&self, id: &str) -> bool {
        self.profile(id)
            .is_some_and(|profile| profile.kind == ThemeProfileKind::Layer)
    }

    /// `id`'s own document, sparse: no registry-defaults merge — `loof-style`'s
    /// own render-time `registry_layer` (`crate::style`) is already the base layer under the
    /// Theme layer, for every real consumer of these values (the GPUI host, the revision hash),
    /// so materializing every param's default here a second time was pure redundancy, and the one
    /// thing that made a base Theme's own document indistinguishable — to `originOf`/`cascadeOf`
    /// and to the Simple editor's own inherited/modified state — from something the user actually
    /// customized. `ThemeLibrary`'s whole API is id-native, and
    /// so is the whole IPC protocol above it: the handful of places that still need a
    /// legacy CSS name (an Effect's `var()` binding, an old package's import) translate at their
    /// own boundary, via `crate::theme_keys` — never inside this type.
    pub(crate) fn resolved_profile_values(
        &self,
        id: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        let profile = self
            .profile(id)
            .ok_or_else(|| format!("Theme `{id}` does not exist"))?;
        Ok(profile.values.clone())
    }

    /// The Theme that reaches no surface in particular: the base Theme and the layers that apply
    /// everywhere, in order. It is what Settings and the popups show; a layer with targets is not in
    /// it ([`Self::style_stack`] keeps those).
    pub(crate) fn composed_values(
        &self,
        base_id: &str,
        active_layers: &[String],
    ) -> Result<BTreeMap<String, String>, String> {
        self.composed_values_in(base_id, active_layers, &self.state.layer_targets)
    }

    /// [`Self::composed_values`] for a candidate table of targets.
    pub(crate) fn composed_values_in(
        &self,
        base_id: &str,
        active_layers: &[String],
        targets: &LayerTargets,
    ) -> Result<BTreeMap<String, String>, String> {
        Ok(self
            .style_stack(base_id, active_layers, targets, None)?
            .global())
    }

    /// The ordered pile of a composition, ready to be composed once per surface: the
    /// base Theme's document, then each layer with the targets it has in `targets`. `replaced`
    /// stands in for the document of one layer, as in a preview.
    pub(crate) fn style_stack(
        &self,
        base_id: &str,
        layers: &[String],
        targets: &LayerTargets,
        replaced: Option<(&str, &BTreeMap<String, String>)>,
    ) -> Result<crate::style::LayerStack, String> {
        if self.is_layer(base_id) {
            return Err(format!("Theme `{base_id}` is a layer, not a base Theme"));
        }
        let base = self.resolved_profile_values(base_id)?;
        self.stack_over(base, layers, targets, replaced)
    }

    /// The pile of a composition whose base document is `base_values` (a draft that is not saved
    /// yet) instead of the stored one.
    pub(crate) fn style_stack_over(
        &self,
        base_values: BTreeMap<String, String>,
        layers: &[String],
        targets: &LayerTargets,
    ) -> Result<crate::style::LayerStack, String> {
        self.stack_over(base_values, layers, targets, None)
    }

    fn stack_over(
        &self,
        base: BTreeMap<String, String>,
        layers: &[String],
        targets: &LayerTargets,
        replaced: Option<(&str, &BTreeMap<String, String>)>,
    ) -> Result<crate::style::LayerStack, String> {
        let mut stack = Vec::with_capacity(layers.len());
        for id in layers {
            let profile = self
                .profile(id)
                .ok_or_else(|| format!("Theme layer `{id}` does not exist"))?;
            if profile.kind != ThemeProfileKind::Layer {
                return Err(format!("Theme `{id}` is not a layer"));
            }
            let values = match replaced {
                Some((replaced_id, values)) if replaced_id == id => values.clone(),
                _ => profile.values.clone(),
            };
            stack.push(crate::style::StackLayer {
                id: id.clone(),
                targets: targets.get(id).cloned(),
                values,
            });
        }
        Ok(crate::style::LayerStack::new(base, stack))
    }

    #[cfg(test)]
    pub(crate) fn active_composed_values(&self) -> Result<BTreeMap<String, String>, String> {
        self.composed_values(self.active_id(), self.active_layer_ids())
    }

    /// Splits `live_values` (id-keyed) between the active base Theme and each active layer, by
    /// last-writer-wins ownership of the token. It used to reconcile live
    /// manual CSS edits against the stored profile on every activation; that caller is gone (there
    /// is no more live CSS to reconcile). Kept `#[cfg(test)]` as a still-meaningful unit of "who
    /// owns this token" splitting logic.
    #[cfg(test)]
    pub(crate) fn values_for_active_capture(
        &self,
        live_values: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, BTreeMap<String, String>>, String> {
        let mut captured = BTreeMap::from([(
            self.active_id().to_owned(),
            self.resolved_profile_values(self.active_id())?,
        )]);
        for id in &self.state.active_layers {
            captured.insert(
                id.clone(),
                self.profile(id)
                    .ok_or_else(|| format!("active Theme layer `{id}` does not exist"))?
                    .values
                    .clone(),
            );
        }
        for (name, value) in live_values {
            let owner = self
                .state
                .active_layers
                .iter()
                .rev()
                .find(|id| {
                    self.profile(id)
                        .is_some_and(|profile| profile.values.contains_key(name))
                })
                .map(String::as_str)
                .unwrap_or_else(|| self.active_id());
            captured
                .get_mut(owner)
                .expect("capture owner is active")
                .insert(name.clone(), value.clone());
        }
        Ok(captured)
    }

    pub(crate) fn profile(&self, id: &str) -> Option<&ThemeProfile> {
        self.themes.get(id).map(|stored| &stored.profile)
    }

    #[cfg(test)]
    pub(crate) fn profile_ids(&self) -> Vec<String> {
        self.themes.keys().cloned().collect()
    }

    /// The revision of the stored document `id`.
    pub(crate) fn revision(&self, id: &str) -> Option<&str> {
        self.themes.get(id).map(|stored| stored.revision.as_str())
    }

    /// Where the library lives (`library.toml` and the documents).
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// `active_values` is only echoed as `"composed_values"` (the full active composition, for a
    /// caller that wants it without recomputing). Every save/preview conflict
    /// check compares against a Theme's *own* stored-profile revision uniformly (`prepare_update`,
    /// active or not) — so each entry's `"revision"` below is always `stored.revision`, never a
    /// separate "current appearance" hash the way the active Theme's used to be pre-3c.
    pub(crate) fn snapshot(
        &self,
        active_values: &BTreeMap<String, String>,
        _active_revision: &str,
    ) -> Value {
        let befores = self.before_ids();
        let themes = self
            .themes
            .values()
            .map(|stored| {
                let base_active = stored.profile.id == self.state.active_theme;
                let layer_active = self.state.active_layers.contains(&stored.profile.id);
                let active = base_active || layer_active;
                let bundled = stored
                    .profile
                    .provenance
                    .as_ref()
                    .is_some_and(|provenance| provenance.source == "bundled");
                let original = bundled
                    .then_some(stored.profile.id.as_str())
                    .and_then(|id| self.bundled_originals.get(id))
                    .map(|profile| {
                        json!({
                            "name": profile.name,
                            "description": profile.description,
                            "values": profile.values
                        })
                    });
                let values = if stored.profile.kind == ThemeProfileKind::Layer {
                    stored.profile.values.clone()
                } else {
                    self.resolved_profile_values(&stored.profile.id)
                        .unwrap_or_else(|_| stored.profile.values.clone())
                };
                let id = stored.profile.id.as_str();
                json!({
                    "id": stored.profile.id,
                    "name": stored.profile.name,
                    "version": stored.profile.version,
                    // The gloof release of what the user accepted last of a shipped Theme,
                    // which Settings shows in place of `version`: that one never changes.
                    "shipped_in": bundled.then(|| self.accepted_shipped_in(id)).flatten(),
                    "author": stored.profile.author,
                    "description": stored.profile.description,
                    "provenance": stored.profile.provenance,
                    "kind": stored.profile.kind,
                    "active": active,
                    "undeletable": self.is_undeletable(&stored.profile.id),
                    "deletable": !active && !self.is_undeletable(&stored.profile.id),
                    "original": original,
                    // The document accepted last, when it is not the one gloof ships
                    // now: `Your changes` compares with it. Absent in the common case, where
                    // the two are the same.
                    "reference": bundled
                        .then(|| self.references.get(&stored.profile.id))
                        .flatten()
                        .filter(|reference| {
                            self.bundled_originals
                                .get(&stored.profile.id)
                                .is_none_or(|shipped| shipped.values != reference.values)
                        })
                        .map(|reference| &reference.values),
                    "update": self.update_for(id).map(|update| {
                        let mut update = update.to_json();
                        // The gloof release that ships it.
                        update["shipped_in"] = json!(self.shipped_in_now(id));
                        update
                    }),
                    "before": befores
                        .contains(&stored.profile.id)
                        .then(|| self.read_before(&stored.profile.id))
                        .flatten()
                        .map(|(_, before)| before.to_json()),
                    "revision": &stored.revision,
                    "values": values
                })
            })
            .collect::<Vec<_>>();
        // The ordered documents behind the active composition (base
        // Theme first, then each active layer, activation order) — exactly what settings.js needs
        // to feed `loofThemeEngine.originOf`/`cascadeOf` for the advanced editor's per-param origin
        // ("Default" / "Theme <name>" / "Layer <name>") without re-deriving the stack itself from
        // `themes`/`active_layers` client-side. Each entry's `values` is that document's own sparse
        // document (never registry-defaults-merged), matching every other sparse surface of this
        // snapshot.
        let mut stack = Vec::new();
        if let Some(base_profile) = self.profile(&self.state.active_theme) {
            stack.push(json!({
                "kind": "base",
                "id": base_profile.id,
                "name": base_profile.name,
                "values": self
                    .resolved_profile_values(&base_profile.id)
                    .unwrap_or_else(|_| base_profile.values.clone()),
            }));
        }
        for layer_id in &self.state.active_layers {
            if let Some(layer_profile) = self.profile(layer_id) {
                stack.push(json!({
                    "kind": "layer",
                    "id": layer_profile.id,
                    "name": layer_profile.name,
                    "values": layer_profile.values.clone(),
                    "targets": self.state.layer_targets.get(layer_id),
                }));
            }
        }
        json!({
            "active_theme": self.state.active_theme,
            "active_layers": self.state.active_layers,
            "layer_targets": self.state.layer_targets,
            "composed_values": active_values,
            "stack": stack,
            "shipped_removed": self.shipped_removed_json(),
            "themes": themes
        })
    }

    pub(crate) fn prepare_update(
        &self,
        id: &str,
        expected_revision: Option<&str>,
        requested_name: Option<&str>,
        requested_description: Option<&str>,
        values: BTreeMap<String, String>,
        check_revision: bool,
    ) -> Result<PreparedThemeProfile, String> {
        let stored = self
            .themes
            .get(id)
            .ok_or_else(|| format!("Theme `{id}` does not exist"))?;
        if let Some(name) = requested_name
            && id == BASE_THEME_ID
            && name.trim() != stored.profile.name
        {
            return Err(format!("Theme `{id}` keeps its name"));
        }
        if check_revision && expected_revision.is_some_and(|expected| expected != stored.revision) {
            return Err(format!("conflict:{}", stored.revision));
        }
        let mut profile = stored.profile.clone();
        if let Some(name) = requested_name {
            validate_name(name)?;
            profile.name = name.trim().to_owned();
        }
        if let Some(description) = requested_description {
            validate_description(description)?;
            profile.description =
                (!description.trim().is_empty()).then(|| description.trim().to_owned());
        }
        profile.values = match profile.kind {
            ThemeProfileKind::Base => strip_redundant_keys(values),
            ThemeProfileKind::Layer => values,
        };
        validate_profile(&profile)?;
        let updated_body = serialize(&profile)?;
        Ok(PreparedThemeProfile {
            id: id.to_owned(),
            previous_body: Some(stored.body.clone()),
            revision: revision(updated_body.as_bytes()),
            updated_body,
            profile,
        })
    }

    pub(crate) fn prepare_duplicate(
        &self,
        source_id: &str,
        source_values: BTreeMap<String, String>,
        requested_name: &str,
        requested_description: Option<&str>,
    ) -> Result<PreparedThemeProfile, String> {
        validate_name(requested_name)?;
        let source = self
            .themes
            .get(source_id)
            .ok_or_else(|| format!("Theme `{source_id}` does not exist"))?;
        let id = unique_id(&self.themes, requested_name);
        let profile = ThemeProfile {
            format: FORMAT_VERSION,
            id: id.clone(),
            name: requested_name.trim().to_owned(),
            version: "1.0.0".to_owned(),
            kind: source.profile.kind,
            author: None,
            // The copy keeps the source's words unless it was given its own; empty is none.
            description: match requested_description.map(str::trim) {
                Some("") => None,
                Some(text) => Some(text.to_owned()),
                None => source.profile.description.clone(),
            },
            provenance: Some(ThemeProvenance {
                source: "duplicate".to_owned(),
                item: Some(source_id.to_owned()),
            }),
            values: match source.profile.kind {
                ThemeProfileKind::Base => strip_redundant_keys(source_values),
                ThemeProfileKind::Layer => source_values,
            },
        };
        validate_profile(&profile)?;
        let updated_body = serialize(&profile)?;
        Ok(PreparedThemeProfile {
            id,
            previous_body: None,
            revision: revision(updated_body.as_bytes()),
            updated_body,
            profile,
        })
    }

    pub(crate) fn export_profile(
        &self,
        id: &str,
        values: BTreeMap<String, String>,
    ) -> Result<(String, String), String> {
        let stored = self
            .themes
            .get(id)
            .ok_or_else(|| format!("Theme `{id}` does not exist"))?;
        let mut profile = stored.profile.clone();
        profile.values = match profile.kind {
            ThemeProfileKind::Base => strip_redundant_keys(values),
            ThemeProfileKind::Layer => values,
        };
        validate_profile(&profile)?;
        let filename =
            crate::share_name::shared_file_name(&profile.name, &profile.id, ".gloof-theme");
        Ok((filename, serialize(&profile)?))
    }

    pub(crate) fn decode_import(body: &str) -> Result<ThemeProfile, String> {
        if body.len() > 1024 * 1024 {
            return Err("Theme import exceeds 1 MiB".to_owned());
        }
        let profile: ThemeProfile =
            toml::from_str(body).map_err(|error| format!("Theme import is invalid: {error}"))?;
        let (profile, unknown, pruned) = migrate_profile_to_current(profile)?;
        if !unknown.is_empty() {
            eprintln!(
                "[loof-core] Theme import `{}`: {} CSS name(s) without a registry alias, kept as-is: {}",
                profile.id,
                unknown.len(),
                unknown.join(", ")
            );
        }
        if pruned > 0 {
            eprintln!(
                "[loof-core] Theme import `{}`: {pruned} redundant key(s) removed (already equal \
                 to their inherited/default value)",
                profile.id
            );
        }
        validate_profile(&profile)?;
        Ok(profile)
    }

    pub(crate) fn prepare_import(
        &self,
        mut profile: ThemeProfile,
        values: BTreeMap<String, String>,
    ) -> Result<PreparedThemeProfile, String> {
        profile.values = match profile.kind {
            ThemeProfileKind::Base => strip_redundant_keys(values),
            ThemeProfileKind::Layer => values,
        };
        if self.themes.contains_key(&profile.id) {
            profile.id = unique_id(&self.themes, &profile.name);
        }
        profile.provenance = Some(ThemeProvenance {
            source: "import".to_owned(),
            item: profile.provenance.and_then(|value| value.item),
        });
        validate_profile(&profile)?;
        let updated_body = serialize(&profile)?;
        Ok(PreparedThemeProfile {
            id: profile.id.clone(),
            previous_body: None,
            revision: revision(updated_body.as_bytes()),
            updated_body,
            profile,
        })
    }

    /// A new layer called `name` (made unique with a numeric suffix if the library already has a
    /// Theme of that name) holding `values`, under a free identifier. Not written.
    pub(crate) fn prepare_new_layer(
        &self,
        name: &str,
        values: BTreeMap<String, String>,
        provenance: Option<ThemeProvenance>,
        reserved: &[&PreparedThemeProfile],
    ) -> Result<PreparedThemeProfile, String> {
        self.prepare_new_layer_as(None, name, values, provenance, reserved)
    }

    /// [`Self::prepare_new_layer`] under the identifier `id` the client chose (a layer it started in
    /// its draft is known to it by that identifier before the save): refused when the library has it.
    pub(crate) fn prepare_new_layer_as(
        &self,
        id: Option<&str>,
        name: &str,
        values: BTreeMap<String, String>,
        provenance: Option<ThemeProvenance>,
        reserved: &[&PreparedThemeProfile],
    ) -> Result<PreparedThemeProfile, String> {
        let name = self.free_name(name, reserved);
        validate_name(&name)?;
        let id = match id {
            Some(id) => {
                validate_id(id)?;
                if self.themes.contains_key(id) || reserved.iter().any(|other| other.id == id) {
                    return Err(format!("Theme `{id}` already exists"));
                }
                id.to_owned()
            }
            None => unique_id_with(
                |candidate| {
                    self.themes.contains_key(candidate)
                        || reserved.iter().any(|other| other.id == candidate)
                },
                &name,
            ),
        };
        let profile = ThemeProfile {
            format: FORMAT_VERSION,
            id: id.clone(),
            name,
            version: "1.0.0".to_owned(),
            kind: ThemeProfileKind::Layer,
            author: None,
            description: None,
            provenance,
            values,
        };
        validate_profile(&profile)?;
        let updated_body = serialize(&profile)?;
        Ok(PreparedThemeProfile {
            id,
            previous_body: None,
            revision: revision(updated_body.as_bytes()),
            updated_body,
            profile,
        })
    }

    /// Whether a Theme other than `id` carries `name` (case apart): a layer renamed to it would be
    /// two of a kind.
    pub(crate) fn name_taken_besides(&self, name: &str, id: &str) -> bool {
        self.themes
            .iter()
            .filter(|(other, _)| other.as_str() != id)
            .any(|(_, stored)| stored.profile.name.trim().eq_ignore_ascii_case(name.trim()))
    }

    /// `name`, or `name 2`, `name 3`... the first that no Theme of the library carries (case apart).
    fn free_name(&self, name: &str, reserved: &[&PreparedThemeProfile]) -> String {
        let name: String = name.trim().chars().take(76).collect();
        let taken = |candidate: &str| {
            self.themes
                .values()
                .map(|stored| stored.profile.name.as_str())
                .chain(reserved.iter().map(|other| other.profile.name.as_str()))
                .any(|existing| existing.eq_ignore_ascii_case(candidate))
        };
        if !taken(&name) {
            return name;
        }
        (2..)
            .map(|suffix| format!("{name} {suffix}"))
            .find(|candidate| !taken(candidate))
            .expect("an unbounded range holds a free name")
    }

    /// The document of the layer whose provenance says it came from `item` of `source`, if any: how
    /// a migration that was cut short finds the layer it already wrote.
    pub(crate) fn layer_from(&self, source: &str, item: &str) -> Option<&ThemeProfile> {
        self.themes
            .values()
            .map(|stored| &stored.profile)
            .find(|profile| {
                profile.kind == ThemeProfileKind::Layer
                    && profile.provenance.as_ref().is_some_and(|provenance| {
                        provenance.source == source && provenance.item.as_deref() == Some(item)
                    })
            })
    }

    /// The removal of the layer `id`. A layer gloof ships goes too: the removal is
    /// `shipped`, and the composition the save writes remembers it in `dismissed_bundled`.
    pub(crate) fn prepare_layer_removal(&self, id: &str) -> Result<PreparedThemeRemoval, String> {
        let stored = self
            .themes
            .get(id)
            .ok_or_else(|| format!("Theme `{id}` does not exist"))?;
        if stored.profile.kind != ThemeProfileKind::Layer {
            return Err(format!("Theme `{id}` is not a layer that can be removed"));
        }
        Ok(PreparedThemeRemoval {
            id: id.to_owned(),
            previous_body: stored.body.clone(),
            shipped: self.is_bundled(id) && self.bundled_originals.contains_key(id),
        })
    }

    pub(crate) fn write_removal(&self, prepared: &PreparedThemeRemoval) -> Result<(), String> {
        match fs::remove_file(profile_path(&self.root, &prepared.id)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("Theme `{}` removal failed: {error}", prepared.id)),
        }
    }

    pub(crate) fn rollback_removal(&self, prepared: &PreparedThemeRemoval) -> Result<(), String> {
        config::write_atomic(
            &profile_path(&self.root, &prepared.id),
            &prepared.previous_body,
        )
        .map_err(|error| format!("Theme `{}` rollback failed: {error}", prepared.id))
    }

    pub(crate) fn publish_removal(&mut self, prepared: PreparedThemeRemoval) {
        self.themes.remove(&prepared.id);
        // A Theme that is gone has no update to offer.
        self.references.remove(&prepared.id);
    }

    pub(crate) fn write_profile(&self, prepared: &PreparedThemeProfile) -> Result<(), String> {
        config::write_atomic(
            &profile_path(&self.root, &prepared.id),
            &prepared.updated_body,
        )
        .map_err(|error| format!("Theme `{}` save failed: {error}", prepared.id))
    }

    pub(crate) fn rollback_profile(&self, prepared: &PreparedThemeProfile) -> Result<(), String> {
        let path = profile_path(&self.root, &prepared.id);
        if let Some(previous) = prepared.previous_body.as_deref() {
            config::write_atomic(&path, previous)
                .map_err(|error| format!("Theme `{}` rollback failed: {error}", prepared.id))
        } else {
            fs::remove_file(&path)
                .map_err(|error| format!("Theme `{}` rollback failed: {error}", prepared.id))
        }
    }

    pub(crate) fn publish_profile(&mut self, prepared: PreparedThemeProfile) {
        self.themes.insert(
            prepared.id,
            StoredTheme {
                profile: prepared.profile,
                revision: prepared.revision,
                body: prepared.updated_body,
            },
        );
    }

    pub(crate) fn prepare_activation(&self, id: &str) -> Result<PreparedThemeActivation, String> {
        if !self.themes.contains_key(id) {
            return Err(format!("Theme `{id}` does not exist"));
        }
        if self.is_layer(id) {
            return Err(format!("Theme `{id}` is a layer, not a base Theme"));
        }
        let state = ThemeLibraryState::new(
            id.to_owned(),
            self.state.active_layers.clone(),
            self.state.layer_targets.clone(),
            self.state.dismissed_bundled.clone(),
        );
        Ok(PreparedThemeActivation {
            previous_body: self.state_body()?,
            updated_body: serialize(&state)?,
            active_theme: id.to_owned(),
            active_layers: state.active_layers,
            layer_targets: state.layer_targets,
            dismissed_bundled: state.dismissed_bundled,
        })
    }

    pub(crate) fn prepare_layer_toggle(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<PreparedThemeActivation, String> {
        if !self.is_layer(id) {
            return Err(format!("Theme `{id}` is not a layer"));
        }
        let mut active_layers = self.state.active_layers.clone();
        active_layers.retain(|active| active != id);
        if enabled {
            active_layers.push(id.to_owned());
        }
        // Turning a layer off keeps its targets.
        let state = ThemeLibraryState::new(
            self.state.active_theme.clone(),
            active_layers.clone(),
            self.state.layer_targets.clone(),
            self.state.dismissed_bundled.clone(),
        );
        Ok(PreparedThemeActivation {
            previous_body: self.state_body()?,
            updated_body: serialize(&state)?,
            active_theme: state.active_theme,
            active_layers,
            layer_targets: state.layer_targets,
            dismissed_bundled: state.dismissed_bundled,
        })
    }

    /// Prepares the activation of a complete composition (base Theme + ordered layers) in a single
    /// write of `library.toml`. `None` when the requested composition is already
    /// the active one: nothing to write. `targets` is the complete table of the composition (a layer
    /// with no entry applies everywhere). `dismissed` are the shipped layers the same save removes:
    /// they join `dismissed_bundled` in this very write. The caller has validated the
    /// ids ([`Self::composition_issues`]).
    pub(crate) fn prepare_composition(
        &self,
        base: &str,
        layers: &[String],
        targets: &LayerTargets,
        dismissed: &BTreeSet<String>,
    ) -> Result<Option<PreparedThemeActivation>, String> {
        let targets = normalized_targets(targets);
        let mut dismissed_bundled = self.state.dismissed_bundled.clone();
        dismissed_bundled.extend(dismissed.iter().cloned());
        if self.state.active_theme == base
            && self.state.active_layers == layers
            && self.state.layer_targets == targets
            && self.state.dismissed_bundled == dismissed_bundled
        {
            return Ok(None);
        }
        let state =
            ThemeLibraryState::new(base.to_owned(), layers.to_vec(), targets, dismissed_bundled);
        Ok(Some(PreparedThemeActivation {
            previous_body: self.state_body()?,
            updated_body: serialize(&state)?,
            active_theme: state.active_theme,
            active_layers: state.active_layers,
            layer_targets: state.layer_targets,
            dismissed_bundled: state.dismissed_bundled,
        }))
    }

    /// Consistency of a candidate composition with the installed documents: `(relative path, stable
    /// code, message)` per inconsistency. `base` must be an installed Theme that is not a layer;
    /// each layer must be installed (or be one of `pending`, which the same request creates), be a
    /// layer and appear only once. The paths are `base` and
    /// `layers[i]` (`targets.<layer>` for a table): the caller gives them their prefix.
    pub(crate) fn composition_issues(
        &self,
        base: Option<&str>,
        layers: Option<&[String]>,
        targets: Option<&LayerTargets>,
        pending: &BTreeSet<String>,
    ) -> Vec<(String, &'static str, String)> {
        let mut issues = Vec::new();
        if let Some(base) = base {
            if !self.contains(base) {
                issues.push((
                    "base".to_owned(),
                    "unknown_theme",
                    format!("Theme `{base}` is not installed"),
                ));
            } else if self.is_layer(base) {
                issues.push((
                    "base".to_owned(),
                    "not_a_base",
                    format!("Theme `{base}` is a layer, not a base Theme"),
                ));
            }
        }
        let mut seen = BTreeSet::new();
        for (index, id) in layers.unwrap_or_default().iter().enumerate() {
            let path = format!("layers[{index}]");
            if pending.contains(id) && !self.contains(id) {
                // A layer the same request creates: it takes the place the list gives it.
                if !seen.insert(id.as_str()) {
                    issues.push((
                        path,
                        "duplicate_layer",
                        format!("layer `{id}` is listed more than once"),
                    ));
                }
            } else if !self.contains(id) {
                issues.push((
                    path,
                    "unknown_layer",
                    format!("layer `{id}` is not installed"),
                ));
            } else if !self.is_layer(id) {
                issues.push((
                    path,
                    "not_a_layer",
                    format!("Theme `{id}` is a base Theme, not a layer"),
                ));
            } else if !seen.insert(id.as_str()) {
                issues.push((
                    path,
                    "duplicate_layer",
                    format!("layer `{id}` is listed more than once"),
                ));
            }
        }
        for (id, list) in targets.into_iter().flatten() {
            let path = format!("targets.{id}");
            if pending.contains(id) && !self.contains(id) {
                // A layer the same request creates: only its targets are checked.
                if let Some(bad) = list.iter().find(|target| !is_valid_target(target)) {
                    issues.push((
                        path,
                        "invalid_target",
                        format!("`{bad}` cannot name an instance or a type"),
                    ));
                }
            } else if !self.is_layer(id) {
                issues.push((
                    path,
                    "not_a_layer",
                    format!("`{id}` is not an installed layer"),
                ));
            } else if list.is_empty() {
                issues.push((
                    path,
                    "empty_targets",
                    format!("layer `{id}` has no target: leave it out to apply it everywhere"),
                ));
            } else if let Some(bad) = list.iter().find(|target| !is_valid_target(target)) {
                issues.push((
                    path,
                    "invalid_target",
                    format!("`{bad}` cannot name an instance or a type"),
                ));
            }
        }
        issues
    }

    /// `library.toml` as it is on disk, or its canonical serialization if the file has disappeared:
    /// the body to restore if an activation has to be undone.
    fn state_body(&self) -> Result<String, String> {
        fs::read_to_string(self.root.join(STATE_FILE)).or_else(|_| serialize(&self.state))
    }

    /// Undoes an activation already written by [`Self::write_activation`].
    pub(crate) fn rollback_activation(
        &self,
        prepared: &PreparedThemeActivation,
    ) -> Result<(), String> {
        config::write_atomic(&self.root.join(STATE_FILE), &prepared.previous_body)
            .map_err(|error| format!("Theme activation rollback failed: {error}"))
    }

    pub(crate) fn write_activation(
        &self,
        prepared: &PreparedThemeActivation,
    ) -> Result<(), String> {
        config::write_atomic(&self.root.join(STATE_FILE), &prepared.updated_body)
            .map_err(|error| format!("Theme activation failed: {error}"))
    }

    pub(crate) fn publish_activation(&mut self, prepared: PreparedThemeActivation) {
        self.state.active_theme = prepared.active_theme;
        self.state.active_layers = prepared.active_layers;
        self.state.layer_targets = prepared.layer_targets;
        self.state.dismissed_bundled = prepared.dismissed_bundled;
    }

    pub(crate) fn delete_profile(&mut self, id: &str) -> Result<(), String> {
        let stored = self
            .themes
            .get(id)
            .ok_or_else(|| format!("Theme `{id}` does not exist"))?;
        if id == self.state.active_theme
            || self.state.active_layers.iter().any(|active| active == id)
        {
            return Err(format!("active Theme `{id}` cannot be deleted"));
        }
        if self.is_undeletable(id) {
            return Err(format!(
                "Theme `{id}` is the fallback Theme and cannot be deleted"
            ));
        }

        let bundled = stored
            .profile
            .provenance
            .as_ref()
            .is_some_and(|provenance| provenance.source == "bundled");
        let path = profile_path(&self.root, id);
        if bundled {
            let previous_state = serialize(&self.state)?;
            let mut updated_state = self.state.clone();
            updated_state.dismissed_bundled.insert(id.to_owned());
            let updated_body = serialize(&updated_state)?;
            config::write_atomic(&self.root.join(STATE_FILE), &updated_body)
                .map_err(|error| format!("Theme `{id}` deletion state failed: {error}"))?;
            if let Err(error) = fs::remove_file(&path) {
                return match config::write_atomic(&self.root.join(STATE_FILE), &previous_state) {
                    Ok(()) => Err(format!("Theme `{id}` deletion failed: {error}")),
                    Err(rollback) => Err(format!(
                        "Theme `{id}` deletion failed ({error}); state rollback also failed ({rollback})"
                    )),
                };
            }
            self.state = updated_state;
        } else {
            fs::remove_file(&path)
                .map_err(|error| format!("Theme `{id}` deletion failed: {error}"))?;
        }
        self.themes.remove(id);
        self.references.remove(id);
        // The reach of a layer that is gone goes with it.
        if self.state.layer_targets.remove(id).is_some() {
            config::write_atomic(&self.root.join(STATE_FILE), &serialize(&self.state)?)
                .map_err(|error| format!("Theme `{id}` deletion state failed: {error}"))?;
        }
        Ok(())
    }
}

/// Why a Theme cannot be restored to its original preset (`settings.theme.restore`).
#[derive(Debug)]
pub(crate) enum RestoreError {
    /// The Theme is not installed.
    Unknown(String),
    /// State refusal: neither bundled, nor restorable, or already identical to its origin. Nothing
    /// is written.
    Refused(String),
    /// The preset could not be validated or serialized.
    Failed(String),
}

/// Restoration of a bundled Theme to its original content (provenance `bundled`,
/// `bundled_originals`).
impl ThemeLibrary {
    /// Prepares the restoration of `id`: its name, description and values take those of the
    /// embedded preset; the rest of the document (provenance, version, author) stays as is. Refused
    /// when the Theme is not bundled (imported, duplicated, created) or is already identical to its
    /// origin. `gloof` restores like the others. No revision check: the action is immediate and
    /// atomic under the
    /// Settings lock, with no draft on the core side.
    pub(crate) fn prepare_restore(&self, id: &str) -> Result<PreparedThemeProfile, RestoreError> {
        let stored = self
            .themes
            .get(id)
            .ok_or_else(|| RestoreError::Unknown(format!("unknown Theme `{id}`")))?;
        let bundled = stored
            .profile
            .provenance
            .as_ref()
            .is_some_and(|provenance| provenance.source == "bundled");
        if !bundled {
            return Err(RestoreError::Refused(format!(
                "Theme `{id}` is not a bundled Theme: there is no original to restore"
            )));
        }
        let original = self.bundled_originals.get(id).ok_or_else(|| {
            RestoreError::Refused(format!("Theme `{id}` has no original preset to restore"))
        })?;
        let mut profile = stored.profile.clone();
        profile.name.clone_from(&original.name);
        profile.description.clone_from(&original.description);
        profile.values = match profile.kind {
            ThemeProfileKind::Base => strip_redundant_keys(original.values.clone()),
            ThemeProfileKind::Layer => original.values.clone(),
        };
        if profile == stored.profile {
            return Err(RestoreError::Refused(format!(
                "Theme `{id}` already matches its original preset"
            )));
        }
        validate_profile(&profile).map_err(RestoreError::Failed)?;
        let updated_body = serialize(&profile).map_err(RestoreError::Failed)?;
        Ok(PreparedThemeProfile {
            id: id.to_owned(),
            previous_body: Some(stored.body.clone()),
            revision: revision(updated_body.as_bytes()),
            updated_body,
            profile,
        })
    }
}

impl ThemeLibrary {
    /// The Theme or layer ships with gloof (provenance `bundled`).
    pub(crate) fn is_bundled(&self, id: &str) -> bool {
        self.themes.get(id).is_some_and(|stored| {
            stored
                .profile
                .provenance
                .as_ref()
                .is_some_and(|provenance| provenance.source == "bundled")
        })
    }
}

/// Where the references of the shipped documents live, beside the documents of the library. A
/// directory is no Theme: the library reads files only.
const REFERENCE_DIR: &str = "shipped";

fn reference_path(root: &Path, id: &str) -> PathBuf {
    root.join(REFERENCE_DIR)
        .join(format!("{id}.{PROFILE_EXTENSION}"))
}

/// The answer to an update the Updates page gives ([`ThemeLibrary::prepare_theme_update`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum UpdateAnswer {
    /// Take the update: the changes, and gloof's value for the conflicts the user chose.
    Update,
    /// Keep the document as it is; this version is not offered again.
    Keep,
    /// Return to the document and the reference as they were before the last `Update`.
    Back,
}

/// Where the state from before the last `Update` of each shipped document lives, under
/// [`REFERENCE_DIR`]: one `<id>.toml` per document, replaced by the next `Update` and removed by
/// `Go back`.
const BEFORE_DIR: &str = "before";

/// The state a shipped document had before its last `Update` (`shipped/before/<id>.toml`): what
/// `Go back` returns to. The two documents are kept as the library's own text, so that they read
/// back through the same migration as any other document.
#[derive(Debug, Serialize, Deserialize)]
struct BeforeFile {
    /// The local date of the update, `YYYY-MM-DD`.
    date: String,
    /// The version of the reference before the update.
    from: String,
    /// The version gloof shipped, which the update took.
    to: String,
    /// The gloof release that shipped what the update took. Absent from the files of
    /// earlier builds, and while the Theme waits for its stamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shipped_in: Option<String>,
    /// The user's document as it was written before the update.
    document: String,
    /// The reference as it was before the update.
    reference: String,
}

/// A [`BeforeFile`] that was read and whose documents parse.
struct BeforeState {
    date: String,
    from: String,
    to: String,
    shipped_in: Option<String>,
    document: ThemeProfile,
    reference: ThemeProfile,
}

impl BeforeState {
    /// The `before` entry of the snapshot of the library.
    fn to_json(&self) -> Value {
        json!({
            "date": self.date,
            "from": self.from,
            "to": self.to,
            "shipped_in": self.shipped_in,
            "values": self.document.values,
        })
    }
}

/// The `before` file of a document as it must be after a save, ready to be written (`None`
/// `updated_body`: the file goes).
#[derive(Debug)]
pub(crate) struct PreparedBefore {
    id: String,
    /// The file as it was (`None`: there was none).
    previous_body: Option<String>,
    updated_body: Option<String>,
}

/// What one answer to an update writes besides the document the save already writes.
#[derive(Debug)]
pub(crate) struct PreparedUpdateAnswer {
    /// The reference once the answer is given.
    pub reference: PreparedReference,
    /// The `before` file (`Update` writes it, `Back` removes it, `Keep` leaves it).
    pub before: Option<PreparedBefore>,
    /// The document, when the save does not write it: the core prepared it for the answer.
    pub document: Option<PreparedThemeProfile>,
    /// The version the document the save writes must take (the draft carries the values).
    pub document_version: Option<String>,
}

/// The local date as `YYYY-MM-DD`.
fn local_date() -> String {
    // SAFETY: one documented read into a value of the stack.
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay)
}

fn remove_if_present(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}

fn before_path(root: &Path, id: &str) -> PathBuf {
    root.join(REFERENCE_DIR)
        .join(BEFORE_DIR)
        .join(format!("{id}.{PROFILE_EXTENSION}"))
}

/// The document is one gloof shipped (provenance `bundled`).
fn is_shipped_document(profile: &ThemeProfile) -> bool {
    profile
        .provenance
        .as_ref()
        .is_some_and(|provenance| provenance.source == "bundled")
}

/// The update `shipped` is to the document the user accepted last (`reference`), for the document
/// `stored` the user has. `None` when the values did not change, or when the user already has all
/// that changes.
fn update_between(
    reference: &ThemeProfile,
    shipped: &ThemeProfile,
    stored: &ThemeProfile,
) -> Option<crate::theme_updates::ThemeUpdate> {
    // The common case, cheap: nothing shipped differently.
    if reference.values == shipped.values {
        return None;
    }
    // The shipped Themes are sparse already (no key that says what the registry says, a test holds
    // them to it), like the documents the library writes: the values compare as they are.
    let diff = crate::theme_updates::compare(&reference.values, &shipped.values, &stored.values);
    (!diff.is_empty()).then(|| crate::theme_updates::ThemeUpdate {
        from: reference.version.clone(),
        to: shipped.version.clone(),
        diff,
    })
}

/// A document stored by the library (a reference, or the document of a `before` file) read back at
/// the current format. `None` when it cannot be read or migrated: the callers never treat that as
/// fatal.
fn parse_stored_profile(body: &str) -> Option<ThemeProfile> {
    let profile = toml::from_str::<ThemeProfile>(body).ok()?;
    if profile.format == FORMAT_VERSION {
        Some(profile)
    } else {
        migrate_profile_to_current(profile)
            .ok()
            .map(|(profile, _, _)| profile)
    }
}

/// The references of the shipped documents that are installed, read from `shipped/`.
///
/// A document with no reference (the library predates them, or it just came with this version) gets
/// the shipped one: nothing is waiting at the first start. A reference whose values equal the
/// shipped ones follows the shipped document (a new description or version is no update), and so does
/// one that changes nothing the user does not already have. Any other difference is an update waiting
/// for an answer. A reference that cannot be read or written is not fatal: the document has no update
/// until the next start.
fn settle_references(
    root: &Path,
    themes: &BTreeMap<String, StoredTheme>,
    shipped: &BTreeMap<String, ThemeProfile>,
) -> BTreeMap<String, ThemeProfile> {
    let mut references = BTreeMap::new();
    let marker = root.join(REFERENCE_DIR).join(FORMER_VALUES_MARKER);
    let offer_former = !marker.exists();
    for (id, original) in shipped {
        let Some(stored) = themes.get(id) else {
            continue;
        };
        if !is_shipped_document(&stored.profile) {
            continue;
        }
        let path = reference_path(root, id);
        let mut read = fs::read_to_string(&path)
            .ok()
            .and_then(|body| parse_stored_profile(&body));
        if offer_former {
            let base = read.as_ref().unwrap_or(original);
            if let Some(adjusted) = with_former_values(id, base, &stored.profile) {
                match write_reference_file(&path, &adjusted) {
                    Ok(()) => read = Some(adjusted),
                    Err(error) => {
                        eprintln!(
                            "[loof-core] reference of Theme `{id}` could not be written: {error}"
                        );
                    }
                }
            }
        }
        let waiting = read
            .as_ref()
            .filter(|reference| update_between(reference, original, &stored.profile).is_some());
        if let Some(reference) = waiting {
            references.insert(id.clone(), reference.clone());
            continue;
        }
        if read.as_ref() != Some(original)
            && let Err(error) = write_reference_file(&path, original)
        {
            eprintln!("[loof-core] reference of Theme `{id}` could not be written: {error}");
            continue;
        }
        references.insert(id.clone(), original.clone());
    }
    if offer_former {
        let written = marker
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&marker, "1\n"));
        if let Err(error) = written {
            eprintln!(
                "[loof-core] marker of the former shipped values could not be written: {error}"
            );
        }
    }
    references
}

/// Writes a reference of a shipped document.
fn write_reference_file(path: &Path, profile: &ThemeProfile) -> Result<(), String> {
    let body = serialize(profile)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    config::write_atomic(path, &body).map_err(|error| error.to_string())
}

/// The values earlier versions of the shipped Themes put in a user's document and the current ones
/// no longer ship, key by key (generated by `scripts/former-shipped-values.py`).
const FORMER_SHIPPED_VALUES: &str = include_str!("../assets/former-shipped-values.json");

/// Beside the references: the pass that offers those values again has run. It runs once, so
/// that `Keep mine` holds afterwards.
const FORMER_VALUES_MARKER: &str = "former-values-offered";

type FormerValues = BTreeMap<String, BTreeMap<String, Vec<String>>>;

fn former_shipped_values() -> &'static FormerValues {
    static TABLE: std::sync::LazyLock<FormerValues> = std::sync::LazyLock::new(|| {
        serde_json::from_str(FORMER_SHIPPED_VALUES).unwrap_or_else(|error| {
            eprintln!("[loof-core] the former shipped values could not be read: {error}");
            FormerValues::new()
        })
    });
    &TABLE
}

/// For each Theme and layer gloof ships, the fingerprint of its values and the gloof release that
/// shipped them first, written by `scripts/shipped-theme-stamps.py`. No version of a shipped
/// Theme is kept by hand: `package.ps1` stamps each Theme whose values changed with the version it
/// packages. A stamp without a release (`null`) waits for the next one: the Theme then shows none.
const SHIPPED_THEME_STAMPS: &str = include_str!("../assets/shipped-theme-stamps.json");

/// The stamp of one shipped Theme or layer.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ShippedStamp {
    /// [`content_fingerprint`] of its values.
    fingerprint: String,
    /// The gloof release that shipped these values first, `None` until one is packaged.
    gloof: Option<String>,
}

type ShippedStamps = BTreeMap<String, ShippedStamp>;

fn shipped_stamps() -> &'static ShippedStamps {
    static TABLE: std::sync::LazyLock<ShippedStamps> = std::sync::LazyLock::new(|| {
        serde_json::from_str(SHIPPED_THEME_STAMPS).unwrap_or_else(|error| {
            eprintln!("[loof-core] the stamps of the shipped Themes could not be read: {error}");
            ShippedStamps::new()
        })
    });
    &TABLE
}

/// The fingerprint of a document's content: its values, sorted by key, one `key<TAB>value` line
/// each. Name, description and version are left out: changing them is no update.
/// `scripts/shipped-theme-stamps.py` computes the same.
pub(crate) fn content_fingerprint(values: &BTreeMap<String, String>) -> String {
    let mut hasher = Sha256::new();
    for (key, value) in values {
        hasher.update(key.as_bytes());
        hasher.update(b"\t");
        hasher.update(value.as_bytes());
        hasher.update(b"\n");
    }
    format!("sha256:{}", loof_update::lower_hex(&hasher.finalize()))
}

/// The gloof release that shipped `values` as the Theme `id`, when they are the values its stamp
/// names and that stamp has a release.
fn shipped_in_with(
    stamps: &ShippedStamps,
    id: &str,
    values: &BTreeMap<String, String>,
) -> Option<String> {
    let stamp = stamps.get(id)?;
    if stamp.fingerprint != content_fingerprint(values) {
        return None;
    }
    stamp.gloof.clone().filter(|version| !version.is_empty())
}

fn shipped_in(id: &str, values: &BTreeMap<String, String>) -> Option<String> {
    shipped_in_with(shipped_stamps(), id, values)
}

/// `reference`, with each key where the user's document still holds a value an earlier gloof
/// shipped set to that value: that is what gloof shipped last there, as far as the document goes.
/// The update then offers the current value as a change, which `Keep mine` declines. Before
/// that, a document older than the references kept such values forever, as if the user had chosen
/// them. `None` when no key holds one.
fn with_former_values(
    id: &str,
    reference: &ThemeProfile,
    stored: &ThemeProfile,
) -> Option<ThemeProfile> {
    adjust_with_former(former_shipped_values().get(id)?, reference, stored)
}

fn adjust_with_former(
    former: &BTreeMap<String, Vec<String>>,
    reference: &ThemeProfile,
    stored: &ThemeProfile,
) -> Option<ThemeProfile> {
    let mut adjusted = reference.clone();
    let mut changed = false;
    for (key, values) in former {
        let Some(yours) = stored.values.get(key) else {
            continue;
        };
        if values.contains(yours) && reference.values.get(key) != Some(yours) {
            adjusted.values.insert(key.clone(), yours.clone());
            changed = true;
        }
    }
    changed.then_some(adjusted)
}

/// Updates to the shipped documents, and their return after a removal.
impl ThemeLibrary {
    /// The update waiting for `id`, if any: the shipped document differs from the one the user
    /// accepted last, and the user's document does not already have all of it.
    pub(crate) fn update_for(&self, id: &str) -> Option<crate::theme_updates::ThemeUpdate> {
        let stored = self.themes.get(id)?;
        if !is_shipped_document(&stored.profile) {
            return None;
        }
        update_between(
            self.references.get(id)?,
            self.bundled_originals.get(id)?,
            &stored.profile,
        )
    }

    /// The reference of `id` moved to the document gloof ships now, ready to be written: how
    /// `Accept`, `Keep mine` and `Restore original` settle an update. `Ok(None)`: it already is.
    pub(crate) fn prepare_reference(&self, id: &str) -> Result<Option<PreparedReference>, String> {
        let stored = self
            .themes
            .get(id)
            .ok_or_else(|| format!("Theme `{id}` does not exist"))?;
        let shipped = self
            .bundled_originals
            .get(id)
            .filter(|_| is_shipped_document(&stored.profile))
            .ok_or_else(|| format!("Theme `{id}` is not shipped with gloof: it has no update"))?;
        if self.references.get(id) == Some(shipped) {
            return Ok(None);
        }
        Ok(Some(PreparedReference {
            id: id.to_owned(),
            previous_body: fs::read_to_string(reference_path(&self.root, id)).ok(),
            updated_body: serialize(shipped)?,
            profile: shipped.clone(),
        }))
    }

    pub(crate) fn write_reference(&self, prepared: &PreparedReference) -> Result<(), String> {
        let path = reference_path(&self.root, &prepared.id);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)
                .map_err(|error| format!("Theme `{}` reference failed: {error}", prepared.id))?;
        }
        config::write_atomic(&path, &prepared.updated_body)
            .map_err(|error| format!("Theme `{}` reference failed: {error}", prepared.id))
    }

    pub(crate) fn rollback_reference(&self, prepared: &PreparedReference) -> Result<(), String> {
        let path = reference_path(&self.root, &prepared.id);
        let undone = match prepared.previous_body.as_deref() {
            Some(previous) => {
                config::write_atomic(&path, previous).map_err(|error| error.to_string())
            }
            None => match fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(error.to_string())
                }
                _ => Ok(()),
            },
        };
        undone
            .map_err(|error| format!("Theme `{}` reference rollback failed: {error}", prepared.id))
    }

    pub(crate) fn publish_reference(&mut self, prepared: PreparedReference) {
        self.references.insert(prepared.id, prepared.profile);
    }

    /// The gloof release that shipped what this build ships as `id`.
    fn shipped_in_now(&self, id: &str) -> Option<String> {
        shipped_in(id, &self.bundled_originals.get(id)?.values)
    }

    /// The gloof release that shipped the document the user accepted last as `id`: the
    /// version a shipped Theme shows. `None` when that document is older than the stamp.
    fn accepted_shipped_in(&self, id: &str) -> Option<String> {
        let accepted = self
            .references
            .get(id)
            .or_else(|| self.bundled_originals.get(id))?;
        shipped_in(id, &accepted.values)
    }

    /// The shipped Themes and layers with an update waiting, with the gloof release that ships it
    /// (empty until one is packaged), in the order of their ids: what the Bar's update
    /// element shows. The version of the documents is not shown: it never changes.
    pub(crate) fn updates_waiting_versions(&self) -> Vec<loof_ipc::update::ThemeWaiting> {
        self.themes
            .values()
            .filter_map(|stored| {
                self.update_for(&stored.profile.id)?;
                Some(loof_ipc::update::ThemeWaiting {
                    id: stored.profile.id.clone(),
                    name: stored.profile.name.clone(),
                    version: self.shipped_in_now(&stored.profile.id).unwrap_or_default(),
                })
            })
            .collect()
    }

    /// The names of the shipped Themes and layers with a new version waiting for an answer.
    pub(crate) fn updates_waiting(&self) -> Vec<String> {
        self.themes
            .values()
            .filter(|stored| self.update_for(&stored.profile.id).is_some())
            .map(|stored| stored.profile.name.clone())
            .collect()
    }

    /// The answer to the update of `id`, ready to be written by the transaction of `settings.save`
    /// (amendment of 10 November 2026). `use_shipped` names the conflicts the user settled
    /// with gloof's value; `writes_document` says the same save writes the document of `id` itself
    /// (the draft already carries the changes), in which case the core leaves it alone and only
    /// reports the version it must take.
    ///
    /// Refused, with a message for the user's page, when `id` is unknown or not shipped, when no
    /// update waits for `Update` and `Keep`, when `use_shipped` names a key the update would not
    /// leave the user's, and when `Back` has no readable `before` file.
    pub(crate) fn prepare_theme_update(
        &self,
        id: &str,
        answer: UpdateAnswer,
        use_shipped: &[String],
        writes_document: bool,
    ) -> Result<PreparedUpdateAnswer, String> {
        let stored = self
            .themes
            .get(id)
            .ok_or_else(|| format!("Theme `{id}` does not exist"))?;
        if !is_shipped_document(&stored.profile) {
            return Err(format!(
                "Theme `{id}` is not shipped with gloof: it has no update"
            ));
        }
        let no_update = || format!("Theme `{id}` has no update waiting");
        match answer {
            UpdateAnswer::Keep => {
                self.update_for(id).ok_or_else(no_update)?;
                let reference = self.prepare_reference(id)?.ok_or_else(no_update)?;
                Ok(PreparedUpdateAnswer {
                    reference,
                    before: None,
                    document: None,
                    document_version: None,
                })
            }
            UpdateAnswer::Update => {
                let update = self.update_for(id).ok_or_else(no_update)?;
                for key in use_shipped {
                    if !update.diff.kept.iter().any(|kept| kept.key == *key) {
                        return Err(format!(
                            "`{key}` is not a setting of Theme `{id}` that the update leaves yours"
                        ));
                    }
                }
                let reference = self.prepare_reference(id)?.ok_or_else(no_update)?;
                let before = BeforeFile {
                    date: local_date(),
                    from: update.from.clone(),
                    to: update.to.clone(),
                    shipped_in: self.shipped_in_now(id),
                    document: stored.body.clone(),
                    reference: match self.references.get(id) {
                        Some(previous) => serialize(previous)?,
                        None => String::new(),
                    },
                };
                let before = PreparedBefore {
                    id: id.to_owned(),
                    previous_body: fs::read_to_string(before_path(&self.root, id)).ok(),
                    updated_body: Some(
                        toml::to_string(&before)
                            .map_err(|error| format!("Theme `{id}` before file failed: {error}"))?,
                    ),
                };
                if writes_document {
                    return Ok(PreparedUpdateAnswer {
                        reference,
                        before: Some(before),
                        document: None,
                        document_version: Some(update.to),
                    });
                }
                // The core applies the update itself: what gloof changes and the user did not
                // touch, then gloof's value for each conflict the user settled that way.
                let mut values = update.diff.applied_to(&stored.profile.values);
                for kept in update
                    .diff
                    .kept
                    .iter()
                    .filter(|kept| use_shipped.contains(&kept.key))
                {
                    match &kept.proposed {
                        Some(proposed) => {
                            values.insert(kept.key.clone(), proposed.clone());
                        }
                        None => {
                            values.remove(&kept.key);
                        }
                    }
                }
                let mut profile = stored.profile.clone();
                profile.values = match profile.kind {
                    ThemeProfileKind::Base => strip_redundant_keys(values),
                    ThemeProfileKind::Layer => values,
                };
                profile.version = update.to;
                validate_profile(&profile)?;
                let updated_body = serialize(&profile)?;
                Ok(PreparedUpdateAnswer {
                    reference,
                    before: Some(before),
                    document: Some(PreparedThemeProfile {
                        id: id.to_owned(),
                        previous_body: Some(stored.body.clone()),
                        revision: revision(updated_body.as_bytes()),
                        updated_body,
                        profile,
                    }),
                    document_version: None,
                })
            }
            UpdateAnswer::Back => {
                let (raw, state) = self
                    .read_before(id)
                    .ok_or_else(|| format!("Theme `{id}` has nothing to go back to"))?;
                let reference = PreparedReference {
                    id: id.to_owned(),
                    previous_body: fs::read_to_string(reference_path(&self.root, id)).ok(),
                    updated_body: serialize(&state.reference)?,
                    profile: state.reference,
                };
                let before = PreparedBefore {
                    id: id.to_owned(),
                    previous_body: Some(raw),
                    updated_body: None,
                };
                if writes_document {
                    return Ok(PreparedUpdateAnswer {
                        reference,
                        before: Some(before),
                        document: None,
                        document_version: Some(state.document.version),
                    });
                }
                validate_profile(&state.document)?;
                let updated_body = serialize(&state.document)?;
                Ok(PreparedUpdateAnswer {
                    reference,
                    before: Some(before),
                    document: Some(PreparedThemeProfile {
                        id: id.to_owned(),
                        previous_body: Some(stored.body.clone()),
                        revision: revision(updated_body.as_bytes()),
                        updated_body,
                        profile: state.document,
                    }),
                    document_version: None,
                })
            }
        }
    }

    /// The `before` file of `id` as it is on disk, and what it holds. `None` when there is none or
    /// it cannot be read: `Go back` is then not offered, which never is an error.
    fn read_before(&self, id: &str) -> Option<(String, BeforeState)> {
        let raw = fs::read_to_string(before_path(&self.root, id)).ok()?;
        let file: BeforeFile = toml::from_str(&raw).ok()?;
        let document = parse_stored_profile(&file.document).filter(|profile| profile.id == id)?;
        let reference = parse_stored_profile(&file.reference).filter(|profile| profile.id == id)?;
        Some((
            raw,
            BeforeState {
                date: file.date,
                from: file.from,
                to: file.to,
                shipped_in: file.shipped_in,
                document,
                reference,
            },
        ))
    }

    /// The ids that have a file in `shipped/before/`, so that the snapshot reads no other.
    fn before_ids(&self) -> BTreeSet<String> {
        let Ok(entries) = fs::read_dir(self.root.join(REFERENCE_DIR).join(BEFORE_DIR)) else {
            return BTreeSet::new();
        };
        let suffix = format!(".{PROFILE_EXTENSION}");
        entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                name.strip_suffix(&suffix).map(str::to_owned)
            })
            .collect()
    }

    pub(crate) fn write_before(&self, prepared: &PreparedBefore) -> Result<(), String> {
        let path = before_path(&self.root, &prepared.id);
        let written = match prepared.updated_body.as_deref() {
            Some(body) => {
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
                }
                config::write_atomic(&path, body).map_err(|error| error.to_string())
            }
            None => remove_if_present(&path),
        };
        written.map_err(|error| format!("Theme `{}` before file failed: {error}", prepared.id))
    }

    pub(crate) fn rollback_before(&self, prepared: &PreparedBefore) -> Result<(), String> {
        let path = before_path(&self.root, &prepared.id);
        let undone = match prepared.previous_body.as_deref() {
            Some(previous) => {
                if let Some(dir) = path.parent() {
                    let _ = fs::create_dir_all(dir);
                }
                config::write_atomic(&path, previous).map_err(|error| error.to_string())
            }
            None => remove_if_present(&path),
        };
        undone.map_err(|error| {
            format!(
                "Theme `{}` before file rollback failed: {error}",
                prepared.id
            )
        })
    }

    /// The shipped Themes and layers the user removed that gloof still ships, in the order of their
    /// ids: what `Bring them back` reinstalls.
    pub(crate) fn shipped_removed(&self) -> Vec<&ThemeProfile> {
        self.bundled_originals
            .values()
            .filter(|profile| {
                profile.id != BASE_THEME_ID
                    && self.state.dismissed_bundled.contains(&profile.id)
                    && !self.themes.contains_key(&profile.id)
            })
            .collect()
    }

    /// The removed shipped documents as the snapshot of the library carries them.
    fn shipped_removed_json(&self) -> Value {
        let of_kind = |kind: ThemeProfileKind| {
            self.shipped_removed()
                .into_iter()
                .filter(|profile| profile.kind == kind)
                .map(|profile| json!({ "id": profile.id, "name": profile.name }))
                .collect::<Vec<_>>()
        };
        json!({
            "themes": of_kind(ThemeProfileKind::Base),
            "layers": of_kind(ThemeProfileKind::Layer),
        })
    }

    /// `Bring them back`: reinstalls the shipped documents of `kind` the user removed, as gloof
    /// ships them (each with its reference), and forgets that they were removed. Immediate; the
    /// documents are written first, then `library.toml`, and a failure puts back what was written.
    /// Answers the ids reinstalled.
    pub(crate) fn bring_back(&mut self, kind: ThemeProfileKind) -> Result<Vec<String>, String> {
        let documents: Vec<ThemeProfile> = self
            .shipped_removed()
            .into_iter()
            .filter(|profile| profile.kind == kind)
            .cloned()
            .collect();
        if documents.is_empty() {
            return Err("no shipped Theme or layer of that kind was removed".to_owned());
        }
        let mut written: Vec<(PreparedThemeProfile, PreparedReference)> = Vec::new();
        let mut updated_state = self.state.clone();
        for profile in &documents {
            validate_profile(profile)?;
            let body = serialize(profile)?;
            updated_state.dismissed_bundled.remove(&profile.id);
            written.push((
                PreparedThemeProfile {
                    id: profile.id.clone(),
                    previous_body: None,
                    revision: revision(body.as_bytes()),
                    updated_body: body.clone(),
                    profile: profile.clone(),
                },
                PreparedReference {
                    id: profile.id.clone(),
                    previous_body: fs::read_to_string(reference_path(&self.root, &profile.id)).ok(),
                    updated_body: body,
                    profile: profile.clone(),
                },
            ));
        }
        let state_body = serialize(&updated_state)?;
        let previous_state = self.state_body()?;
        let undo = |library: &Self, upto: usize, failed: String| -> String {
            let mut failures = Vec::new();
            for (document, reference) in written[..upto].iter().rev() {
                if let Err(error) = library.rollback_profile(document) {
                    failures.push(error);
                }
                if let Err(error) = library.rollback_reference(reference) {
                    failures.push(error);
                }
            }
            if failures.is_empty() {
                failed
            } else {
                format!("{failed}; rollback also failed ({})", failures.join("; "))
            }
        };
        for (index, (document, reference)) in written.iter().enumerate() {
            let result = self
                .write_profile(document)
                .and_then(|()| self.write_reference(reference));
            if let Err(error) = result {
                // The failing document may be half there: put it back with the ones before it.
                return Err(undo(self, index + 1, error));
            }
        }
        if let Err(error) = config::write_atomic(&self.root.join(STATE_FILE), &state_body) {
            let failed = format!("Theme library state failed: {error}");
            let _ = config::write_atomic(&self.root.join(STATE_FILE), &previous_state);
            return Err(undo(self, written.len(), failed));
        }
        self.state = updated_state;
        let mut ids = Vec::new();
        for (document, reference) in written {
            ids.push(document.id.clone());
            self.publish_profile(document);
            self.publish_reference(reference);
        }
        Ok(ids)
    }
}

/// Bundled Themes shipped after the frozen goldens were captured (the style golden and
/// the Settings snapshot golden): there is no "before" to compare them with, so those
/// goldens skip them. Daylight has a section of its own in the opacity golden, written from
/// its mockup (`crate::effective_golden`).
#[cfg(test)]
pub(crate) const BORN_AFTER_THE_GOLDENS: &[&str] = &[
    "daylight",
    "catppuccin-latte",
    "vivid-neon",
    "red",
    "windy-glass",
];

/// The bundled Theme presets' id and id-keyed `values` overrides — used by the style golden
/// fixtures (reworked for the id-native `Style` layer) to
/// resolve Starter + each Theme without going through the full `ThemeLibrary` machinery.
#[cfg(test)]
pub(crate) fn bundled_theme_overrides()
-> impl Iterator<Item = (&'static str, &'static [(&'static str, &'static str)])> {
    BUNDLED_THEME_PRESETS
        .iter()
        .map(|preset| (preset.id, preset.colors))
}

/// Every shipped document (presets, then layers) as the library installs it.
pub(crate) fn shipped_documents() -> Vec<ThemeProfile> {
    bundled_theme_profiles()
        .into_iter()
        .chain(bundled_layer_profiles())
        .collect()
}

#[cfg(test)]
pub(crate) fn bundled_profiles() -> Vec<ThemeProfile> {
    shipped_documents()
}

fn bundled_theme_profiles() -> Vec<ThemeProfile> {
    BUNDLED_THEME_PRESETS
        .iter()
        .map(|preset| {
            let mut values = BTreeMap::new();
            for (name, value) in preset.colors {
                values.insert((*name).to_owned(), (*value).to_owned());
            }
            ThemeProfile {
                format: FORMAT_VERSION,
                id: preset.id.to_owned(),
                name: preset.name.to_owned(),
                version: SHIPPED_DOCUMENT_VERSION.to_owned(),
                kind: ThemeProfileKind::Base,
                author: Some(preset.author.to_owned()),
                description: Some(preset.description.to_owned()),
                provenance: Some(ThemeProvenance {
                    source: "bundled".to_owned(),
                    item: Some(preset.source.to_owned()),
                }),
                values,
            }
        })
        .collect()
}

/// The shipped layers as library documents (`kind = layer`, provenance `bundled`).
fn bundled_layer_profiles() -> Vec<ThemeProfile> {
    BUNDLED_THEME_LAYERS
        .iter()
        .map(|layer| ThemeProfile {
            format: FORMAT_VERSION,
            id: layer.id.to_owned(),
            name: layer.name.to_owned(),
            version: SHIPPED_DOCUMENT_VERSION.to_owned(),
            kind: ThemeProfileKind::Layer,
            author: Some(BUNDLED_LAYER_AUTHOR.to_owned()),
            description: Some(layer.description.to_owned()),
            provenance: Some(ThemeProvenance {
                source: "bundled".to_owned(),
                item: Some(BUNDLED_LAYER_AUTHOR.to_owned()),
            }),
            values: layer
                .values
                .iter()
                .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
                .collect(),
        })
        .collect()
}

pub(crate) fn validate_profile(profile: &ThemeProfile) -> Result<(), String> {
    if profile.format != FORMAT_VERSION {
        return Err(format!(
            "Theme `{}` uses unsupported format {}",
            profile.id, profile.format
        ));
    }
    validate_id(&profile.id)?;
    validate_name(&profile.name)?;
    if let Some(description) = profile.description.as_deref() {
        validate_description(description)?;
    }
    validate_version(&profile.version)?;
    if profile
        .description
        .as_ref()
        .is_some_and(|description| description.chars().count() > THEME_DESCRIPTION_MAX)
    {
        return Err(format!(
            "Theme description must contain at most {THEME_DESCRIPTION_MAX} characters"
        ));
    }
    if profile.kind == ThemeProfileKind::Layer && profile.values.is_empty() {
        return Err(format!("Theme layer `{}` has no overrides", profile.id));
    }
    Ok(())
}

/// Strips every key from `values` whose stored raw text, once resolved through the registry's own
/// inheritance chain, produces the exact same *typed* `Value` as simply not having that key at all
/// — the redundant-default-materialized-as-an-explicit-override case, caught by
/// comparison rather than by string equality against a precomputed dense map (there is no more such
/// map) so it also catches an equivalent-but-differently-formatted value,
/// e.g. `".50"` vs `"0.5"`, or a `var()` chain that resolves to the same literal a plain literal
/// would. Reuses `crate::style::LegacyResolution` (live, despite its name), the typed-resolution
/// machinery that tells a real edit from a value that only looks different as text.
///
/// A `{other.id}` reference ("Link to…") is skipped outright: it is not
/// CSS-flavoured text the render pipeline's evaluator understands (`theme_layer` passes it through
/// verbatim, and `loof_style::eval` has no `{…}` syntax at all) — judging it through typed
/// resolution would misread the resulting eval failure as "no change" and strip a live link the
/// user explicitly asked for. So is a side of the border of the Bar
/// ([`crate::theme_bar_border::is_bar_border`]).
fn strip_redundant_keys(values: BTreeMap<String, String>) -> BTreeMap<String, String> {
    let resolution = crate::style::LegacyResolution::new();
    let mut result = values;
    for id in result.keys().cloned().collect::<Vec<_>>() {
        let raw = result[&id].clone();
        if raw.starts_with('{') && raw.ends_with('}') {
            continue;
        }
        if crate::theme_bar_border::is_bar_border(&id) {
            continue;
        }
        let mut without = result.clone();
        without.remove(&id);
        if resolution.changes(&without, &id, &raw) == Some(false) {
            result.remove(&id);
        }
    }
    // What stays is written with canonical references (format 7): a `var(--alias)` typed or imported
    // today reads like the one the migration rewrites.
    crate::theme_keys::canonicalize_values(&mut result);
    result
}

pub(crate) fn validate_id(id: &str) -> Result<(), String> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if valid {
        Ok(())
    } else {
        Err(format!("Theme id `{id}` must match [a-z][a-z0-9-]{{0,63}}"))
    }
}

fn validate_name(name: &str) -> Result<(), String> {
    if !name.trim().is_empty() && name.chars().count() <= 80 {
        Ok(())
    } else {
        Err("Theme name must contain 1 to 80 characters".to_owned())
    }
}

fn validate_description(description: &str) -> Result<(), String> {
    if description.trim().chars().count() <= 240 {
        Ok(())
    } else {
        Err("Theme description must contain at most 240 characters".to_owned())
    }
}

fn validate_version(version: &str) -> Result<(), String> {
    let parts = version.split('.').collect::<Vec<_>>();
    if parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        Ok(())
    } else {
        Err(format!(
            "Theme version `{version}` must use major.minor.patch"
        ))
    }
}

fn unique_id(themes: &BTreeMap<String, StoredTheme>, name: &str) -> String {
    unique_id_with(|candidate| themes.contains_key(candidate), name)
}

fn unique_id_with(taken: impl Fn(&str) -> bool, name: &str) -> String {
    let mut base = name
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .collect::<String>();
    while base.contains("--") {
        base = base.replace("--", "-");
    }
    base = base.trim_matches('-').chars().take(56).collect();
    if base.is_empty() || !base.as_bytes()[0].is_ascii_lowercase() {
        base = format!("theme-{base}");
    }
    if !taken(&base) {
        return base;
    }
    for suffix in 2..=9999 {
        let candidate = format!("{base}-{suffix}");
        if !taken(&candidate) {
            return candidate;
        }
    }
    unreachable!("bounded Theme library exhausted all duplicate suffixes")
}

/// Why a Theme file of the library was not read.
enum Unreadable {
    /// The file could not be opened or read (locked, access denied): it may read next time, and
    /// stays where it is.
    Transient(String),
    /// What the file holds is not a Theme this build reads: not UTF-8, not TOML, invalid, of a
    /// newer format, or with the id of another file.
    Damaged(String),
}

fn read_body(path: &Path) -> Result<String, Unreadable> {
    fs::read_to_string(path).map_err(|error| {
        let message = format!("Theme profile `{}` is unavailable: {error}", path.display());
        if error.kind() == std::io::ErrorKind::InvalidData {
            Unreadable::Damaged(message)
        } else {
            Unreadable::Transient(message)
        }
    })
}

fn parse_profile(path: &Path, body: &str) -> Result<ThemeProfile, Unreadable> {
    toml::from_str(body).map_err(|error| {
        Unreadable::Damaged(format!(
            "Theme profile `{}` is invalid: {error}",
            path.display()
        ))
    })
}

/// A Theme file of the library, read, valid and at the path of its id.
fn read_profile(root: &Path, path: &Path) -> Result<(String, ThemeProfile), Unreadable> {
    let body = read_body(path)?;
    let profile = parse_profile(path, &body)?;
    validate_profile(&profile).map_err(Unreadable::Damaged)?;
    let expected = profile_path(root, &profile.id);
    if path != expected {
        return Err(Unreadable::Damaged(format!(
            "Theme profile `{}` must live at `{}`",
            profile.id,
            expected.display()
        )));
    }
    Ok((body, profile))
}

/// A damaged Theme that is neither the active Theme nor an active layer leaves the library, kept
/// byte for byte beside it as `<file>.unreadable.bak`, instead of making every Theme unavailable.
/// The active Theme and the active layers still refuse the library: what
/// the shell shows depends on them.
fn set_aside_if_inactive(
    path: &Path,
    state: &ThemeLibraryState,
    error: String,
) -> Result<(), String> {
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    if stem == state.active_theme || state.active_layers.iter().any(|id| id == stem) {
        return Err(error);
    }
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut backup = path.with_file_name(format!("{name}.unreadable.bak"));
    if backup.exists() {
        let unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        backup = path.with_file_name(format!("{name}.unreadable-{unix_ms}.bak"));
    }
    fs::rename(path, &backup)
        .map_err(|rename| format!("{error}; it could not be set aside: {rename}"))?;
    eprintln!(
        "[loof-core] {error}: set aside as `{}`, the other Themes stay available",
        backup.display()
    );
    Ok(())
}

fn profile_path(root: &Path, id: &str) -> PathBuf {
    root.join(format!("{id}.{PROFILE_EXTENSION}"))
}

pub(crate) fn serialize<T: Serialize>(value: &T) -> Result<String, String> {
    toml::to_string_pretty(value).map_err(|error| format!("Theme serialization failed: {error}"))
}

pub(crate) fn revision(body: &[u8]) -> String {
    format!("sha256:{}", loof_update::lower_hex(&Sha256::digest(body)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn root(name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "loof-theme-library-{name}-{}-{unique}",
            std::process::id()
        ))
    }

    /// Canonical id for a legacy CSS custom-property name (format 4) — panics if the
    /// name isn't a known alias, which is what these tests want: a typo here should fail loudly,
    /// not silently miss the key. `ThemeLibrary`'s whole API is id-native since 3c: every test
    /// fixture below is built with this, not with the CSS names Settings still speaks over the
    /// wire (translated at the `settings.rs` boundary, not inside `themes.rs`).
    fn id_of(css_name: &str) -> &'static str {
        crate::theme_keys::id_for_css_name(css_name)
            .unwrap_or_else(|| panic!("unknown alias: {css_name}"))
    }

    fn values(primary: &str) -> BTreeMap<String, String> {
        BTreeMap::from([
            (id_of("--primary-500").to_owned(), primary.to_owned()),
            // Deliberately NOT shape.radius's real registry default ("8px") —
            // `strip_redundant_keys` now compares against the real registry, not a caller-
            // supplied "factory" stand-in, so a value matching the real default would vanish.
            (id_of("--radius").to_owned(), "9px".to_owned()),
        ])
    }

    #[test]
    fn a_damaged_inactive_theme_is_set_aside_and_the_others_stay_available() {
        let root = root("set-aside");
        drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
        let cases: [(&str, &[u8]); 4] = [
            (
                "zz-truncated.toml",
                b"format = 19\nid = \"zz-truncated\"\nname =",
            ),
            ("zz-not-utf8.toml", b"format = 19\nid = \"\xff\xfe\"\n"),
            (
                "zz-newer.toml",
                b"format = 999\nid = \"zz-newer\"\nname = \"Newer\"\n",
            ),
            (
                "nord.toml",
                b"format = 19\nid = \"elsewhere\"\nname = \"Nord\"\n",
            ),
        ];
        for (file, bytes) in cases {
            fs::write(root.join(file), bytes).unwrap();
        }
        let library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert_eq!(library.active_id(), BASE_THEME_ID);
        for (file, bytes) in cases {
            assert!(!root.join(file).exists() || file == "nord.toml", "{file}");
            assert_eq!(
                fs::read(root.join(format!("{file}.unreadable.bak"))).unwrap(),
                bytes,
                "{file} is kept byte for byte"
            );
        }
        // A shipped Theme set aside is installed again from this build.
        assert!(library.contains("nord"));
        drop(library);

        // Set aside again: the first copy stays.
        fs::write(root.join("zz-truncated.toml"), b"name =").unwrap();
        drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
        let copies = fs::read_dir(&root)
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.starts_with("zz-truncated.toml.unreadable"))
            .count();
        assert_eq!(copies, 2);

        // The active Theme damaged: the library is refused, nothing moves.
        let active = profile_path(&root, BASE_THEME_ID);
        fs::write(&active, b"format = 19\nid =").unwrap();
        assert!(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).is_err());
        assert_eq!(fs::read(&active).unwrap(), b"format = 19\nid =");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn seeds_current_values_and_reopens_without_replacing_them() {
        let root = root("seed");
        // Seeding strips a key against the registry's OWN real default now (no
        // more caller-supplied "factory" stand-in) — `values()`'s own two keys are deliberately
        // not any real registry default (see its own doc comment), so they survive
        // `strip_redundant_keys` and genuinely migrate.
        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(library.active_id(), "my-theme");
        // 9 bundled Themes + 3 bundled layers + the seeded "My theme".
        assert_eq!(
            library.profile_ids().len(),
            BUNDLED_THEME_PRESETS.len() + BUNDLED_THEME_LAYERS.len() + 1
        );
        assert_eq!(
            library.profile("my-theme").unwrap().values[id_of("--primary-500")],
            "#112233"
        );
        assert_eq!(library.profile("my-theme").unwrap().values.len(), 2);
        assert_eq!(
            library.profile("nord").unwrap().values[id_of("--primary-500")],
            "#5e81ac"
        );
        // Sparse now: `nord`'s own document is exactly its bundled preset's own colors — no
        // registry-defaults merge injecting `--radius` or anything else it never declared.
        assert_eq!(
            library.resolved_profile_values("nord").unwrap(),
            library.profile("nord").unwrap().values
        );
        assert!(
            !library
                .profile("nord")
                .unwrap()
                .values
                .contains_key(id_of("--radius"))
        );
        assert!(library.is_undeletable(BASE_THEME_ID));
        let snapshot = library.snapshot(&BTreeMap::new(), "sha256:active");
        let nord_snapshot = snapshot["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "nord")
            .unwrap();
        assert_eq!(nord_snapshot["original"]["name"], "Nord");
        assert_eq!(
            nord_snapshot["original"]["description"],
            "An arctic, north-bluish dark Theme adapted from Nord."
        );
        // The bundled "original" is sparse too — its own colors table, no factory merge.
        assert_eq!(
            nord_snapshot["original"]["values"],
            serde_json::to_value(&library.profile("nord").unwrap().values).unwrap()
        );
        let base_snapshot = snapshot["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == BASE_THEME_ID)
            .unwrap();
        // `gloof` has an original like the other shipped Themes, and no longer a
        // `protected` flag.
        assert_eq!(base_snapshot["original"]["name"], "Gloof");
        assert!(base_snapshot.get("protected").is_none());
        let mut nord: ThemeProfile =
            toml::from_str(&fs::read_to_string(profile_path(&root, "nord")).unwrap()).unwrap();
        nord.name = "My edited Nord".to_owned();
        nord.values
            .insert(id_of("--primary-500").to_owned(), "#123456".to_owned());
        config::write_atomic(&profile_path(&root, "nord"), &serialize(&nord).unwrap()).unwrap();
        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#000000")).unwrap();
        assert_eq!(
            reopened.profile("my-theme").unwrap().values[id_of("--primary-500")],
            "#112233"
        );
        assert_eq!(reopened.active_id(), "my-theme");
        assert_eq!(reopened.profile("nord").unwrap().name, "My edited Nord");
        assert_eq!(
            reopened.profile("nord").unwrap().values[id_of("--primary-500")],
            "#123456"
        );
        let reopened_snapshot = reopened.snapshot(&values("#112233"), "sha256:active");
        let reopened_nord = reopened_snapshot["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "nord")
            .unwrap();
        assert_eq!(reopened_nord["values"][id_of("--primary-500")], "#123456");
        assert_eq!(
            reopened_nord["original"]["values"][id_of("--primary-500")],
            "#5e81ac"
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Format 20 lets a Theme carry its Effects' settings, sparsely. A
    /// Theme of format 19 reads as before, without them, and one that carries them keeps them.
    #[test]
    fn format_20_carries_effect_settings_and_a_format_19_theme_reads_without_them() {
        let root = root("effects-in-theme");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join(STATE_FILE),
            "format = 19
active_theme = \"older\"
",
        )
        .unwrap();
        let older = "format = 19
id = \"older\"
name = \"Older\"
version = \"1.0.0\"

[values]
\"bar.background\" = \"#102030\"
";
        fs::write(profile_path(&root, "older"), older).unwrap();
        let carrying = format!(
            "format = {FORMAT_VERSION}
id = \"carrying\"
name = \"Carrying\"
version = \"1.0.0\"

[values]
\"effects.liquid.amount\" = \"2\"
\"effects.surface-motion.flyout\" = \"0\"
\"effects.dock-organic-motion.magnification\" = \"1.8\"
"
        );
        fs::write(profile_path(&root, "carrying"), &carrying).unwrap();

        for _ in 0..2 {
            let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
            let older = library.profile("older").unwrap();
            assert_eq!(older.format, FORMAT_VERSION);
            assert!(!older.values.keys().any(|id| id.starts_with("effects.")));
            assert_eq!(older.values["bar.background"], "#102030");
            let carrying = library.profile("carrying").unwrap();
            assert_eq!(carrying.values["effects.liquid.amount"], "2");
            assert_eq!(carrying.values["effects.surface-motion.flyout"], "0");
            assert_eq!(
                carrying.values["effects.dock-organic-motion.magnification"],
                "1.8"
            );
        }
        assert_eq!(
            fs::read_to_string(profile_path(&root, "older").with_extension("toml.v19.bak"))
                .unwrap(),
            older
        );
        // They are Theme settings: the registry checks them like any other.
        assert!(crate::settings::validate_theme_token("effects.liquid.amount", "3").is_ok());
        assert!(crate::settings::validate_theme_token("effects.liquid.amount", "99").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn format_v1_library_migrates_focus_offsets_once_with_backups() {
        let root = root("focus-center-migration");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        let state = "format = 1\nactive_theme = \"legacy\"\n";
        fs::write(&state_path, state).unwrap();
        let profile_path = profile_path(&root, "legacy");
        let profile = "format = 1\nid = \"legacy\"\nname = \"Legacy\"\nversion = \"1.0.0\"\n\n[values]\n\"--focus-indicator-height\" = \"10px\"\n\"--focus-indicator-offset\" = \"-9px\"\n";
        fs::write(&profile_path, profile).unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(library.profile("legacy").unwrap().format, FORMAT_VERSION);
        assert_eq!(
            library.profile("legacy").unwrap().values[id_of("--focus-indicator-offset")],
            "4px"
        );
        assert!(
            fs::read_to_string(&state_path)
                .unwrap()
                .contains(&format!("format = {FORMAT_VERSION}"))
        );
        assert_eq!(
            fs::read_to_string(state_path.with_extension("toml.v1.bak")).unwrap(),
            state
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v1.bak")).unwrap(),
            profile
        );

        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(
            reopened.profile("legacy").unwrap().values[id_of("--focus-indicator-offset")],
            "4px"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn format_v2_library_and_imports_migrate_popup_surface_tokens_canonically() {
        let root = root("popup-surface-v3-migration");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        let state =
            "format = 2\nactive_theme = \"legacy-base\"\nactive_layers = [\"legacy-layer\"]\n";
        fs::write(&state_path, state).unwrap();
        let base_path = profile_path(&root, "legacy-base");
        let base = r##"format = 2
id = "legacy-base"
name = "Legacy base"
version = "1.0.0"

[values]
"--presentation-background-color" = "#ff0000"
"--popup-surface-background-color" = "#0000ff"
"--flyout-background-color" = "var(--presentation-background-color)"
"##;
        fs::write(&base_path, base).unwrap();
        let layer_path = profile_path(&root, "legacy-layer");
        let layer = r#"format = 2
id = "legacy-layer"
name = "Legacy layer"
version = "1.0.0"
kind = "layer"

[values]
"--presentation-background-opacity" = "0.5"
"#;
        fs::write(&layer_path, layer).unwrap();

        let mut library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated_base = library.profile("legacy-base").unwrap();
        assert_eq!(migrated_base.format, FORMAT_VERSION);
        // The tint keeps the opacity it inherited (the glass setting), now in its alpha.
        assert_eq!(
            migrated_base.values[id_of("--popup-surface-background-color")],
            "color-mix(in srgb, #0000ff calc({material.opacity} * 100%), transparent)",
            "the canonical value must win over its alias"
        );
        // The migrated value (`var(--popup-surface-background-color)`) is now
        // recognized as redundant — it is EXACTLY `surfaces.flyout.background.color`'s own natural
        // inheritance from `surfaces.common.background.color`, so the format-6 migration's
        // `strip_redundant_keys` correctly drops it instead of keeping a no-op override.
        assert!(
            !migrated_base
                .values
                .contains_key(id_of("--flyout-background-color"))
        );
        assert!(
            !migrated_base
                .values
                .contains_key("--presentation-background-color")
        );
        // The layer set only an opacity: it moves into the alpha of the default tint.
        let layer_values = &library.profile("legacy-layer").unwrap().values;
        assert_eq!(
            layer_values[id_of("--popup-surface-background-color")],
            "color-mix(in srgb, {palette.plane.surface} 50%, transparent)"
        );
        assert!(!layer_values.contains_key("surfaces.common.background.opacity"));
        assert!(!layer_values.contains_key("--popup-surface-background-opacity"));
        assert_eq!(
            fs::read_to_string(base_path.with_extension("toml.v2.bak")).unwrap(),
            base
        );
        assert_eq!(
            fs::read_to_string(layer_path.with_extension("toml.v2.bak")).unwrap(),
            layer
        );
        assert_eq!(
            fs::read_to_string(state_path.with_extension("toml.v2.bak")).unwrap(),
            state
        );

        let imported = ThemeLibrary::decode_import(
            r##"format = 2
id = "imported-legacy"
name = "Imported legacy"
version = "1.0.0"

[values]
"--presentation-background-material" = "acrylic"
"--panel-background-material" = "var(--presentation-background-material)"
"##,
        )
        .unwrap();
        assert_eq!(imported.format, FORMAT_VERSION);
        // `decode_import` now migrates through the same format-6 pruning —
        // `--panel-background-material`'s migrated value is EXACTLY
        // `surfaces.panel.background.material`'s own natural inheritance from
        // `surfaces.common.background.material`, so it is already absent here rather than kept as
        // a no-op override (see the export assertions below for the full explanation).
        assert!(
            !imported
                .values
                .contains_key(id_of("--panel-background-material"))
        );
        let imported_values = imported.values.clone();
        let prepared = library
            .prepare_import(imported, imported_values.clone())
            .unwrap();
        library.write_profile(&prepared).unwrap();
        library.publish_profile(prepared);
        let (_, exported) = library
            .export_profile("imported-legacy", imported_values)
            .unwrap();
        assert!(exported.contains(&format!("format = {FORMAT_VERSION}")));
        // The genuinely different value survives export under its canonical id.
        assert!(exported.contains("surfaces.common.background.material"));
        assert!(exported.contains("acrylic"));
        // `--panel-background-material`'s migrated value
        // (`var(--popup-surface-background-material)`) is now recognized as redundant — it is
        // EXACTLY `surfaces.panel.background.material`'s own natural inheritance
        // (`default = "{surfaces.common.background.material}"`), so `export_profile`'s
        // `strip_redundant_keys` correctly drops it instead of writing a no-op override.
        assert!(!exported.contains("panel.background.material"));
        assert!(!exported.contains("--presentation-"));

        fs::remove_dir_all(root).unwrap();
    }

    /// A format-3 profile (CSS-name-keyed, no legacy `--presentation-*`/
    /// pre-v2 focus-offset content involved) migrates its keys alone to canonical registry ids,
    /// backs up the pre-migration file, and a second open of the now-format-4 library is a no-op
    /// (idempotent: no new backup, values unchanged).
    #[test]
    fn migration_v3_to_v4_renames_keys_to_ids_with_backup_and_is_idempotent() {
        let root = root("v3-to-v4-migration");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        let state = "format = 3\nactive_theme = \"legacy-v3\"\n";
        fs::write(&state_path, state).unwrap();
        let profile_path = profile_path(&root, "legacy-v3");
        let profile = "format = 3\nid = \"legacy-v3\"\nname = \"Legacy v3\"\nversion = \"1.0.0\"\n\n[values]\n\"--primary-500\" = \"#123456\"\n\"--dock-frame-radius\" = \"var(--radius-lg)\"\n";
        fs::write(&profile_path, profile).unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated = library.profile("legacy-v3").unwrap();
        assert_eq!(migrated.format, FORMAT_VERSION);
        assert_eq!(migrated.values[id_of("--primary-500")], "#123456");
        // The radius of each corner of the Dock has `{shape.radius-lg}` as its
        // default, which resolves to exactly this raw value — the format-6 migration's
        // `strip_redundant_keys` correctly drops the now-redundant override instead of keeping a
        // no-op copy of the default. (Format 18, copied it onto the four corners first.)
        for corner in ["top-left", "top-right", "bottom-right", "bottom-left"] {
            assert!(
                !migrated
                    .values
                    .contains_key(&format!("dock.frame.radius.{corner}")),
                "{corner}"
            );
        }
        assert!(!migrated.values.contains_key("--dock-frame-radius"));
        assert!(!migrated.values.contains_key("--primary-500"));
        assert!(
            fs::read_to_string(&state_path)
                .unwrap()
                .contains(&format!("format = {FORMAT_VERSION}"))
        );
        assert_eq!(
            fs::read_to_string(state_path.with_extension("toml.v3.bak")).unwrap(),
            state
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v3.bak")).unwrap(),
            profile
        );

        // Idempotence: reopening an already-format-4 library touches neither the profile nor its
        // backup a second time (the migration loop only runs while `state.format < FORMAT_VERSION`).
        let backup_body_before =
            fs::read_to_string(profile_path.with_extension("toml.v3.bak")).unwrap();
        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(
            reopened.profile("legacy-v3").unwrap().values[id_of("--primary-500")],
            "#123456"
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v3.bak")).unwrap(),
            backup_body_before
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Format 6 → 7: a `var(--alias)` the old CSS left in a Theme value (typically a
    /// value the legacy-CSS migration carried over, such as `--dock-item-shadow-color: var(--bg)`)
    /// becomes the canonical reference the editor reads (`{palette.plane.bg}`), with a backup; an alias
    /// the registry does not know stays as written and joins the loss report; reopening is a no-op.
    #[test]
    fn migration_v6_to_v7_rewrites_css_var_references_to_canonical_ones() {
        let root = root("v6-to-v7-var-references");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        let state = "format = 6\nactive_theme = \"legacy-v6\"\n";
        fs::write(&state_path, state).unwrap();
        let profile_path = profile_path(&root, "legacy-v6");
        let profile = "format = 6\nid = \"legacy-v6\"\nname = \"Legacy v6\"\nversion = \"1.0.0\"\n\n[values]\n\"bar.background.color\" = \"var(--not-a-token)\"\n\"dock.frame.margin.bottom\" = \"5px\"\n\"dock.items.gap\" = \"calc(var(--radius) + 2px)\"\n\"dock.items.shadow.color\" = \"var(--bg)\"\n";
        fs::write(&profile_path, profile).unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated = library.profile("legacy-v6").unwrap();
        assert_eq!(migrated.format, FORMAT_VERSION);
        // `var(--bg)` became a reference, then the item shadow, a colour with no opacity of its own
        // any more, took its default opacity (0).
        assert_eq!(
            migrated.values["dock.items.shadow.color"],
            "color-mix(in srgb, {palette.plane.bg} 0%, transparent)"
        );
        assert_eq!(
            migrated.values["dock.items.gap"],
            "calc(var({shape.radius}) + 2px)"
        );
        // Unknown alias: kept as written. Plain literal: untouched.
        assert_eq!(
            migrated.values["bar.background.color"],
            "var(--not-a-token)"
        );
        assert_eq!(migrated.values["dock.frame.margin.bottom"], "5px");
        assert!(
            fs::read_to_string(&state_path)
                .unwrap()
                .contains(&format!("format = {FORMAT_VERSION}"))
        );
        assert_eq!(
            fs::read_to_string(state_path.with_extension("toml.v6.bak")).unwrap(),
            state
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v6.bak")).unwrap(),
            profile
        );
        let report = fs::read_dir(&root)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("migration-v3-to-v4-report-")
            })
            .unwrap_or_else(|| panic!("no migration report written in {}", root.display()));
        let report_body = fs::read_to_string(report.path()).unwrap();
        assert!(report_body.contains("legacy-v6"));
        assert!(report_body.contains("value bar.background.color: --not-a-token"));
        // Heading, blank line, one unindented paragraph (an indented one renders as code).
        assert!(
            report_body.contains(
                ")\n\nEach Theme key becomes a canonical registry identifier. \
                 The CSS names below"
            ),
            "{report_body}"
        );
        assert!(!report_body.contains("  "), "{report_body}");

        let backup_before = fs::read_to_string(profile_path.with_extension("toml.v6.bak")).unwrap();
        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(
            reopened.profile("legacy-v6").unwrap().values,
            migrated.values
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v6.bak")).unwrap(),
            backup_before
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// What a Theme of format 20 holds of Popup motion is version 2's: format 21 converts it to
    /// the score of version 3, in a base Theme and in a layer alike, once, with a `.v20.bak` backup;
    /// a Theme that holds only the switches of the Effect keeps them as they are.
    #[test]
    fn migration_v20_to_v21_converts_popup_motion_to_its_score() {
        let root = root("v20-to-v21-popup-motion");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        fs::write(
            &state_path,
            "format = 20
active_theme = \"springy\"
active_layers = [\"still-layer\"]
",
        )
        .unwrap();
        let base_path = profile_path(&root, "springy");
        let base = "format = 20
id = \"springy\"
name = \"Springy\"
version = \"1.0.0\"

[values]
\"bar.background.color\" = \"#102030\"
\"effects.surface-motion.enter-scale\" = \"1\"
\"effects.surface-motion.distance\" = \"16px\"
\"effects.surface-motion.enter-bounce\" = \"2\"
\"effects.surface-motion.origin\" = \"nearest-edge\"
\"effects.surface-motion.exit\" = \"reverse\"
\"effects.surface-motion.rotation\" = \"30\"
\"effects.surface-motion.panel\" = \"0\"
";
        fs::write(&base_path, base).unwrap();
        let layer_path = profile_path(&root, "still-layer");
        let layer = "format = 20
id = \"still-layer\"
name = \"Still layer\"
version = \"1.0.0\"
kind = \"layer\"

[values]
\"effects.surface-motion.exit\" = \"none\"
\"effects.surface-motion.enter-fade\" = \"0\"
";
        fs::write(&layer_path, layer).unwrap();
        let switches = "format = 20
id = \"switches\"
name = \"Switches\"
version = \"1.0.0\"

[values]
\"effects.surface-motion.enabled\" = \"1\"
\"effects.surface-motion.overlay\" = \"0\"
";
        fs::write(profile_path(&root, "switches"), switches).unwrap();

        let motion = |values: &BTreeMap<String, String>| -> BTreeMap<String, String> {
            values
                .iter()
                .filter_map(|(key, value)| {
                    key.strip_prefix("effects.surface-motion.")
                        .map(|name| (name.to_owned(), value.clone()))
                })
                .collect()
        };
        let expected_base: BTreeMap<String, String> = [
            ("panel", "0"),
            ("zoom", "0"),
            ("slide", "1"),
            ("slide-distance", "16px"),
            ("fade-end", "0.6"),
            ("slide-end", "0.6"),
            ("bounce", "1"),
            ("bounce-overshoot", "2"),
            ("origin", "trigger"),
            ("rotation", "1"),
            ("rotation-angle", "30"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
        let expected_layer: BTreeMap<String, String> = [
            ("fade", "0"),
            ("exit-mirror", "0"),
            ("exit-zoom", "0"),
            ("exit-fade", "0"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
        // Opened twice: the second open converts nothing again.
        for _ in 0..2 {
            let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
            let springy = library.profile("springy").unwrap();
            assert_eq!(springy.format, FORMAT_VERSION);
            assert_eq!(springy.values["bar.background.color"], "#102030");
            assert_eq!(motion(&springy.values), expected_base);
            let still = library.profile("still-layer").unwrap();
            assert_eq!(still.format, FORMAT_VERSION);
            assert_eq!(motion(&still.values), expected_layer);
            let switches = library.profile("switches").unwrap();
            assert_eq!(
                motion(&switches.values),
                BTreeMap::from([
                    ("enabled".to_owned(), "1".to_owned()),
                    ("overlay".to_owned(), "0".to_owned()),
                ])
            );
            // What it wrote is what the registry takes.
            for (key, value) in springy.values.iter().chain(&still.values) {
                assert!(
                    crate::settings::validate_theme_token(key, value).is_ok(),
                    "{key} = {value}"
                );
            }
        }
        assert_eq!(
            fs::read_to_string(base_path.with_extension("toml.v20.bak")).unwrap(),
            base
        );
        assert_eq!(
            fs::read_to_string(layer_path.with_extension("toml.v20.bak")).unwrap(),
            layer
        );
        // An imported Theme of format 20 (a Setup's embedded Theme is read the same way) converts
        // too; one of format 21 is read as version 3's.
        let imported = ThemeLibrary::decode_import(base).unwrap();
        assert_eq!(motion(&imported.values), expected_base);
        let current =
            ThemeLibrary::decode_import(&base.replace("format = 20", "format = 21")).unwrap();
        assert_eq!(
            current.values["effects.surface-motion.rotation"], "30",
            "not converted again"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Format 7 → 8: the Dock tint moved from `dock.frame.background.*` to
    /// `dock.background.color` and `dock.background.opacity`. A stored Theme and a stored layer follow their keys (and the
    /// `{former.id}` references other values hold), with a `.v7.bak` backup; a document that already
    /// holds the new key keeps it; reopening is a no-op.
    #[test]
    fn migration_v7_to_v8_renames_the_dock_tint_ids() {
        let root = root("v7-to-v8-dock-tint");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        let state = "format = 7
active_theme = \"legacy-v7\"
active_layers = [\"tint-layer\"]
";
        fs::write(&state_path, state).unwrap();
        let layer_path = profile_path(&root, "tint-layer");
        let profile_path = profile_path(&root, "legacy-v7");
        let profile = "format = 7
id = \"legacy-v7\"
name = \"Legacy v7\"
version = \"1.0.0\"

[values]
\"dock.frame.background.color\" = \"{palette.plane.overlay}\"
\"dock.frame.background.opacity\" = \"0.35\"
\"dock.frame.margin.bottom\" = \"5px\"
\"dock.items.background.color\" = \"{dock.frame.background.color}\"
";
        fs::write(&profile_path, profile).unwrap();
        let layer_doc = "format = 7
id = \"tint-layer\"
name = \"Tint layer\"
version = \"1.0.0\"
kind = \"layer\"

[values]
\"dock.frame.background.opacity\" = \"0.08\"
\"dock.background.opacity\" = \"0.5\"
\"dock.frame.background.color\" = \"#102030\"
";
        fs::write(&layer_path, layer_doc).unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated = library.profile("legacy-v7").unwrap();
        assert_eq!(migrated.format, FORMAT_VERSION);
        // Format 11: the opacity of the Dock tint moved into the alpha of the tint, and the
        // item fill, a colour with no opacity of its own any more, keeps its default opacity (0).
        assert_eq!(
            migrated.values["dock.background.color"],
            "color-mix(in srgb, {palette.plane.overlay} 35%, transparent)"
        );
        assert!(!migrated.values.contains_key("dock.background.opacity"));
        assert_eq!(migrated.values["dock.frame.margin.bottom"], "5px");
        assert_eq!(
            migrated.values["dock.items.background.color"],
            "color-mix(in srgb, {dock.background.color} 0%, transparent)"
        );
        assert!(
            migrated
                .values
                .keys()
                .all(|key| !key.starts_with("dock.frame.background.")),
            "{:?}",
            migrated.values
        );
        let layer = library.profile("tint-layer").unwrap();
        assert_eq!(layer.format, FORMAT_VERSION);
        // The key the layer already held under the new id wins over the former one (0.5, not 0.08),
        // and its opacity then moves into the alpha of its tint.
        assert_eq!(
            layer.values["dock.background.color"],
            "rgba(16, 32, 48, 0.5)"
        );
        assert_eq!(layer.values.len(), 1);

        assert!(
            fs::read_to_string(&state_path)
                .unwrap()
                .contains(&format!("format = {FORMAT_VERSION}"))
        );
        assert_eq!(
            fs::read_to_string(state_path.with_extension("toml.v7.bak")).unwrap(),
            state
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v7.bak")).unwrap(),
            profile
        );
        assert_eq!(
            fs::read_to_string(layer_path.with_extension("toml.v7.bak")).unwrap(),
            layer_doc
        );

        let backup_before = fs::read_to_string(profile_path.with_extension("toml.v7.bak")).unwrap();
        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(
            reopened.profile("legacy-v7").unwrap().values,
            migrated.values
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v7.bak")).unwrap(),
            backup_before
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Format 9 → 10: `dock.frame.padding.all` leaves the registry. A stored Theme and a
    /// stored layer that carried it get its value expanded onto the four sides (CSS order, the
    /// shorthand wins over a side it used to override), with a `.v9.bak` backup; reopening is a
    /// no-op.
    #[test]
    fn migration_v9_to_v10_expands_the_dock_padding_shorthand() {
        let root = root("v9-to-v10-dock-padding");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        let state = "format = 9
active_theme = \"legacy-v9\"
active_layers = [\"padding-layer\"]
";
        fs::write(&state_path, state).unwrap();
        let layer_path = profile_path(&root, "padding-layer");
        let profile_path = profile_path(&root, "legacy-v9");
        let profile = "format = 9
id = \"legacy-v9\"
name = \"Legacy v9\"
version = \"1.0.0\"

[values]
\"dock.frame.padding.all\" = \"6px 20px 8px\"
\"dock.frame.padding.top\" = \"9px\"
\"dock.frame.margin.bottom\" = \"5px\"
";
        fs::write(&profile_path, profile).unwrap();
        let layer_doc = "format = 9
id = \"padding-layer\"
name = \"Padding layer\"
version = \"1.0.0\"
kind = \"layer\"

[values]
\"dock.frame.padding.all\" = \"4px 12px\"
";
        fs::write(&layer_path, layer_doc).unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated = library.profile("legacy-v9").unwrap();
        assert_eq!(migrated.format, FORMAT_VERSION);
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&migrated.values),
            BTreeMap::from([
                ("dock.frame.padding.top".to_owned(), "6px".to_owned()),
                ("dock.frame.padding.right".to_owned(), "20px".to_owned()),
                ("dock.frame.padding.bottom".to_owned(), "8px".to_owned()),
                ("dock.frame.padding.left".to_owned(), "20px".to_owned()),
                ("dock.frame.margin.bottom".to_owned(), "5px".to_owned()),
            ])
        );
        // A layer keeps all four sides, even those equal to the registry default: it composes over
        // a base that may hold something else.
        let layer = library.profile("padding-layer").unwrap();
        assert_eq!(
            layer.values,
            BTreeMap::from([
                ("dock.frame.padding.top".to_owned(), "4px".to_owned()),
                ("dock.frame.padding.right".to_owned(), "12px".to_owned()),
                ("dock.frame.padding.bottom".to_owned(), "4px".to_owned()),
                ("dock.frame.padding.left".to_owned(), "12px".to_owned()),
            ])
        );

        assert!(
            fs::read_to_string(&state_path)
                .unwrap()
                .contains(&format!("format = {FORMAT_VERSION}"))
        );
        assert_eq!(
            fs::read_to_string(state_path.with_extension("toml.v9.bak")).unwrap(),
            state
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v9.bak")).unwrap(),
            profile
        );
        assert_eq!(
            fs::read_to_string(layer_path.with_extension("toml.v9.bak")).unwrap(),
            layer_doc
        );

        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(
            reopened.profile("legacy-v9").unwrap().values,
            migrated.values
        );
        assert_eq!(
            reopened.profile("padding-layer").unwrap().values,
            layer.values
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Format 9 → 10: `dock.frame.edge-offset.top` (no consumer) leaves the registry. A stored
    /// Theme that carried it, by id or by its CSS name, loses it, and keeps the rest.
    #[test]
    fn migration_v9_to_v10_drops_the_retired_dock_edge_offset_top() {
        let mut profile = padding_profile(
            ThemeProfileKind::Base,
            &[
                ("dock.frame.edge-offset.top", "7px"),
                ("--dock-top", "9px"),
                ("dock.frame.edge-offset.bottom", "5px"),
            ],
        );
        assert!(migrate_dock_edge_offset_top(&mut profile));
        assert_eq!(
            profile.values,
            BTreeMap::from([("dock.frame.edge-offset.bottom".to_owned(), "5px".to_owned())])
        );
        // Nothing to drop the second time, and the migrated document validates.
        assert!(!migrate_dock_edge_offset_top(&mut profile));
        profile.format = FORMAT_VERSION;
        validate_profile(&profile).unwrap();
        // Through the whole migration of a stored profile.
        let stale = padding_profile(
            ThemeProfileKind::Base,
            &[("dock.frame.edge-offset.top", "7px")],
        );
        let (migrated, unknown, _) = migrate_profile_to_current(stale).unwrap();
        let rest = crate::theme_bar_border::without_former_defaults(&migrated.values);
        assert!(rest.is_empty(), "{rest:?}");
        assert!(unknown.is_empty());
        assert_eq!(migrated.format, FORMAT_VERSION);
    }

    /// Format 17 → 18: the Dock's radius, the border widths of the Dock and the popups and
    /// the border width and padding of the Launcher are `compose` nodes of four members. A stored
    /// Theme gets the value of the key copied onto its members, a base Theme without those equal to
    /// the registry default, a layer with all four; a reference to a split key follows it (the first
    /// member elsewhere, the member of the same name in a value that is copied onto a member). A
    /// `.v17.bak` backup is kept, and reopening is a no-op.
    #[test]
    fn migration_v17_to_v18_splits_the_frame_keys() {
        let root = root("v17-to-v18-frame-keys");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        let state = "format = 17
active_theme = \"legacy-v17\"
active_layers = [\"frame-layer\"]
";
        fs::write(&state_path, state).unwrap();
        let layer_path = profile_path(&root, "frame-layer");
        let profile_path = profile_path(&root, "legacy-v17");
        let profile = "format = 17
id = \"legacy-v17\"
name = \"Legacy v17\"
version = \"1.0.0\"

[values]
\"dock.frame.radius\" = \"{shape.radius-lg}\"
\"dock.frame.border.width\" = \"7px\"
\"surfaces.flyout.frame.border.width\" = \"3px\"
\"launcher.frame.border.width\" = \"{surfaces.flyout.frame.border.width}\"
\"launcher.frame.padding\" = \"12px\"
\"dock.items.border.width\" = \"{dock.frame.border.width}\"
\"dock.frame.margin.bottom\" = \"5px\"
";
        fs::write(&profile_path, profile).unwrap();
        let layer_doc = "format = 17
id = \"frame-layer\"
name = \"Frame layer\"
version = \"1.0.0\"
kind = \"layer\"

[values]
\"dock.frame.radius\" = \"{shape.radius-lg}\"
\"launcher.frame.border.width\" = \"{surfaces.flyout.frame.border.width}\"
";
        fs::write(&layer_path, layer_doc).unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated = library.profile("legacy-v17").unwrap();
        assert_eq!(migrated.format, FORMAT_VERSION);
        let mut expected: BTreeMap<String, String> = BTreeMap::from([
            // A reference to a split key reads its first member.
            (
                "dock.items.border.width".to_owned(),
                "{dock.frame.border.width.top}".to_owned(),
            ),
            ("dock.frame.margin.bottom".to_owned(), "5px".to_owned()),
        ]);
        for side in ["top", "right", "bottom", "left"] {
            expected.insert(format!("dock.frame.border.width.{side}"), "7px".to_owned());
            expected.insert(
                format!("surfaces.flyout.frame.border.width.{side}"),
                "3px".to_owned(),
            );
            expected.insert(format!("launcher.frame.padding.{side}"), "12px".to_owned());
        }
        // A base Theme writes no member that equals the registry default: the four corners at
        // `{shape.radius-lg}`, and the Launcher's sides that follow the Flyout's, side by side.
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&migrated.values),
            expected
        );

        // A layer keeps all four members, and each side of the Launcher follows the same side.
        let layer = library.profile("frame-layer").unwrap();
        let mut expected: BTreeMap<String, String> = BTreeMap::new();
        for corner in ["top-left", "top-right", "bottom-right", "bottom-left"] {
            expected.insert(
                format!("dock.frame.radius.{corner}"),
                "{shape.radius-lg}".to_owned(),
            );
        }
        for side in ["top", "right", "bottom", "left"] {
            expected.insert(
                format!("launcher.frame.border.width.{side}"),
                format!("{{surfaces.flyout.frame.border.width.{side}}}"),
            );
        }
        assert_eq!(layer.values, expected);

        assert!(
            fs::read_to_string(&state_path)
                .unwrap()
                .contains(&format!("format = {FORMAT_VERSION}"))
        );
        assert_eq!(
            fs::read_to_string(state_path.with_extension("toml.v17.bak")).unwrap(),
            state
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v17.bak")).unwrap(),
            profile
        );
        assert_eq!(
            fs::read_to_string(layer_path.with_extension("toml.v17.bak")).unwrap(),
            layer_doc
        );

        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(
            reopened.profile("legacy-v17").unwrap().values,
            migrated.values
        );
        assert_eq!(
            reopened.profile("frame-layer").unwrap().values,
            layer.values
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// A document older than format 4 names the keys by their CSS names, which left the
    /// registry with the keys: they split like the ids, `var(--former-name)` in another value reads
    /// the first member, and none of them is a loss to report.
    #[test]
    fn migration_v17_to_v18_splits_the_frame_keys_by_css_name_too() {
        let profile = ThemeProfile {
            format: 3,
            id: "legacy-v3".to_owned(),
            name: "Legacy v3".to_owned(),
            version: "1.0.0".to_owned(),
            kind: ThemeProfileKind::Base,
            author: None,
            description: None,
            provenance: None,
            values: BTreeMap::from([
                ("--dock-frame-radius".to_owned(), "9px".to_owned()),
                ("--flyout-border-width".to_owned(), "2px".to_owned()),
                (
                    "--panel-border-width".to_owned(),
                    "var(--flyout-border-width)".to_owned(),
                ),
            ]),
        };
        let (migrated, unknown, _) = migrate_profile_to_current(profile).unwrap();
        assert!(unknown.is_empty(), "{unknown:?}");
        assert_eq!(migrated.format, FORMAT_VERSION);
        let mut expected: BTreeMap<String, String> = BTreeMap::new();
        for corner in ["top-left", "top-right", "bottom-right", "bottom-left"] {
            expected.insert(format!("dock.frame.radius.{corner}"), "9px".to_owned());
        }
        for side in ["top", "right", "bottom", "left"] {
            expected.insert(
                format!("surfaces.flyout.frame.border.width.{side}"),
                "2px".to_owned(),
            );
            // The Panel followed the Flyout: each side now follows the same side of the Flyout.
            expected.insert(
                format!("surfaces.panel.frame.border.width.{side}"),
                format!("{{surfaces.flyout.frame.border.width.{side}}}"),
            );
        }
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&migrated.values),
            expected
        );
    }

    /// A reference inside an expression follows a split key to its first member, a CSS
    /// name is only replaced whole, and the eight keys are gone from the registry while their
    /// members are in it.
    #[test]
    fn migration_v17_to_v18_rewrites_references_inside_expressions_and_leaves_the_rest() {
        let mut profile = padding_profile(
            ThemeProfileKind::Base,
            &[
                (
                    "dock.items.border.width",
                    "calc({dock.frame.border.width} + 1px)",
                ),
                ("dock.items.padding", "4px"),
            ],
        );
        assert_eq!(migrate_split_frame_keys(&mut profile), 0);
        assert_eq!(
            profile.values["dock.items.border.width"],
            "calc({dock.frame.border.width.top} + 1px)"
        );
        assert_eq!(profile.values["dock.items.padding"], "4px");
        assert_eq!(profile.values.len(), 2);
        let mut text = "var(--flyout-border-width) var(--flyout-border-width-extra)".to_owned();
        replace_css_name(
            &mut text,
            "--flyout-border-width",
            "--flyout-border-top-width",
        );
        assert_eq!(
            text,
            "var(--flyout-border-top-width) var(--flyout-border-width-extra)"
        );
        for key in &SPLIT_FRAME_KEYS {
            for member in key.members {
                assert!(
                    loof_registry::Registry.param(member).is_some(),
                    "{member} is not a registry id"
                );
            }
            assert!(
                loof_registry::Registry.param(key.id).is_none(),
                "{}",
                key.id
            );
        }
    }

    /// Format 12 → 13: the window previews' `dock.preview.*` become
    /// `modules.applications.previews.*`, shared by the Bar and the Dock (`hot` is the hover colour,
    /// `hot-padding` the band, `hot-radius` the corners), keys and `{former.id}` references alike;
    /// the retired `dock.preview.background` is dropped, the Flyout of the Theme drawing it. A
    /// `.v12.bak` backup is kept, and reopening is a no-op.
    #[test]
    fn migration_v12_to_v13_moves_the_dock_previews_to_the_applications_module() {
        let root = root("v12-to-v13-previews");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        let state = "format = 12
active_theme = \"legacy-v12\"
active_layers = []
";
        fs::write(&state_path, state).unwrap();
        let profile_path = profile_path(&root, "legacy-v12");
        let profile = "format = 12
id = \"legacy-v12\"
name = \"Legacy v12\"
version = \"1.0.0\"

[values]
\"dock.preview.height\" = \"240px\"
\"dock.preview.hot\" = \"#be61ce\"
\"dock.preview.hot-padding\" = \"4px\"
\"dock.preview.hot-radius\" = \"{dock.preview.hot-padding}\"
\"dock.preview.background\" = \"#0e1016\"
\"dock.frame.padding.left\" = \"8px\"
";
        fs::write(&profile_path, profile).unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated = library.profile("legacy-v12").unwrap();
        assert_eq!(migrated.format, FORMAT_VERSION);
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&migrated.values),
            BTreeMap::from([
                (
                    "modules.applications.previews.height".to_owned(),
                    "240px".to_owned()
                ),
                (
                    "modules.applications.previews.hover-color".to_owned(),
                    "#be61ce".to_owned()
                ),
                (
                    "modules.applications.previews.band".to_owned(),
                    "4px".to_owned()
                ),
                (
                    "modules.applications.previews.radius".to_owned(),
                    "{modules.applications.previews.band}".to_owned()
                ),
                ("dock.frame.padding.left".to_owned(), "8px".to_owned()),
            ])
        );
        assert!(
            fs::read_to_string(&state_path)
                .unwrap()
                .contains(&format!("format = {FORMAT_VERSION}"))
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v12.bak")).unwrap(),
            profile
        );
        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(
            reopened.profile("legacy-v12").unwrap().values,
            migrated.values
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Format 13 → 14: how the popups enter and leave is the Effect Popup motion's,
    /// the 40 `surfaces.*.animation.*` parameters leave the Theme: keys by id and by CSS name, in a stored
    /// base Theme, a stored layer and a Theme that is not active. A `.v13.bak` backup is kept. What the
    /// active Theme and its layers had set is kept to be handed over, once; reopening is a no-op.
    #[test]
    fn migration_v13_to_v14_drops_the_popup_motion_and_keeps_the_active_themes_for_the_effect() {
        let root = root("v13-to-v14-popup-motion");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        fs::write(
            &state_path,
            "format = 13
active_theme = \"legacy-v13\"
active_layers = [\"slow-layer\"]
",
        )
        .unwrap();
        let base_path = profile_path(&root, "legacy-v13");
        let base = "format = 13
id = \"legacy-v13\"
name = \"Legacy v13\"
version = \"1.0.0\"

[values]
\"surfaces.common.animation.enter.duration\" = \"240ms\"
\"--flyout-exit-animation\" = \"none\"
\"surfaces.panel.frame.radius\" = \"12px\"
";
        fs::write(&base_path, base).unwrap();
        let layer_path = profile_path(&root, "slow-layer");
        let layer = "format = 13
id = \"slow-layer\"
name = \"Slow\"
version = \"1.0.0\"
kind = \"layer\"

[values]
\"surfaces.common.animation.exit.preset\" = \"popup-exit-zoom-center\"
\"surfaces.common.animation.enter.duration\" = \"300ms\"
\"dock.items.gap\" = \"10px\"
";
        fs::write(&layer_path, layer).unwrap();
        let other_path = profile_path(&root, "other");
        let other = "format = 13
id = \"other\"
name = \"Other\"
version = \"1.0.0\"

[values]
\"surfaces.common.animation.enter.preset\" = \"none\"
\"shape.radius\" = \"3px\"
";
        fs::write(&other_path, other).unwrap();

        let mut library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        for (id, kept) in [
            ("legacy-v13", vec!["surfaces.panel.frame.radius"]),
            ("slow-layer", vec!["dock.items.gap"]),
            ("other", vec!["shape.radius"]),
        ] {
            let migrated = library.profile(id).unwrap();
            assert_eq!(migrated.format, FORMAT_VERSION, "{id}");
            // Format 23 writes the border of the Bar in a base Theme, never in a layer.
            let values = match migrated.kind {
                ThemeProfileKind::Base => {
                    crate::theme_bar_border::without_former_defaults(&migrated.values)
                }
                ThemeProfileKind::Layer => migrated.values.clone(),
            };
            assert_eq!(
                values.keys().map(String::as_str).collect::<Vec<_>>(),
                kept,
                "{id}"
            );
        }
        assert!(
            fs::read_to_string(&state_path)
                .unwrap()
                .contains(&format!("format = {FORMAT_VERSION}"))
        );
        for (path, text) in [
            (&base_path, base),
            (&layer_path, layer),
            (&other_path, other),
        ] {
            assert_eq!(
                fs::read_to_string(path.with_extension("toml.v13.bak")).unwrap(),
                text
            );
        }
        // The active base, then the layer over it; the Theme that is not active hands over nothing.
        assert_eq!(
            library.take_surface_motion(),
            Some(BTreeMap::from([
                (
                    "surfaces.common.animation.enter.duration".to_owned(),
                    "300ms".to_owned()
                ),
                (
                    "surfaces.common.animation.exit.preset".to_owned(),
                    "popup-exit-zoom-center".to_owned()
                ),
                (
                    "surfaces.flyout.animation.exit.preset".to_owned(),
                    "none".to_owned()
                ),
            ]))
        );
        assert_eq!(library.take_surface_motion(), None, "handed over once");

        let mut reopened = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(
            reopened.profile("legacy-v13").unwrap().values,
            library.profile("legacy-v13").unwrap().values
        );
        assert_eq!(reopened.take_surface_motion(), None);
        fs::remove_dir_all(root).unwrap();
    }

    /// Format 14 → 15: a stored Theme, a layer and an import that carry the retired Flyout
    /// "Shadow room" (by id or by CSS name) load without it and without a loss report.
    #[test]
    fn migration_v14_to_v15_drops_the_flyout_outer_gap() {
        let body = "format = 14
id = \"shared\"
name = \"Shared\"
version = \"1.0.0\"

[values]
\"surfaces.flyout.geometry.outer-gap\" = \"64px\"
\"--flyout-outer-gap\" = \"12px\"
\"shape.radius\" = \"3px\"
";
        let profile = ThemeLibrary::decode_import(body).unwrap();
        assert_eq!(profile.format, FORMAT_VERSION);
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&profile.values),
            BTreeMap::from([("shape.radius".to_owned(), "3px".to_owned())])
        );
        let stale = ThemeProfile {
            format: 14,
            ..profile.clone()
        };
        let migrated = migrate_profile(stale).unwrap();
        assert!(migrated.unknown.is_empty(), "{:?}", migrated.unknown);
    }

    /// Format 18 → 19: a stored Theme, a layer and an import that carry a parameter nothing
    /// read any more (by id or by CSS name) load without it and without a loss report, and keep
    /// the rest.
    #[test]
    fn migration_v18_to_v19_drops_the_parameters_nothing_read_any_more() {
        let body = "format = 18
id = \"shared\"
name = \"Shared\"
version = \"1.0.0\"

[values]
\"dock.composed.text\" = \"#ffffff\"
\"bar.background.native-glass-enabled\" = \"1\"
\"surfaces.panel.background.highlight-opacity\" = \"0.4\"
\"shell.background.custom-glass.zoom\" = \"1.2\"
\"modules.tray.composed.overflow-gap\" = \"4px\"
\"shape.radius\" = \"3px\"
";
        let profile = ThemeLibrary::decode_import(body).unwrap();
        assert_eq!(profile.format, FORMAT_VERSION);
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&profile.values),
            BTreeMap::from([("shape.radius".to_owned(), "3px".to_owned())])
        );
        // Every listed key goes, under both spellings, and none is reported as a loss: a format 3
        // document names them by their CSS names, which the registry no longer knows.
        let mut values: BTreeMap<String, String> = crate::theme_retired::RETIRED
            .iter()
            .map(|(_, css)| ((*css).to_owned(), "0".to_owned()))
            .collect();
        values.insert("--radius".to_owned(), "3px".to_owned());
        let old = ThemeProfile {
            format: 3,
            values,
            ..profile.clone()
        };
        let migrated = migrate_profile(old).unwrap();
        assert!(migrated.unknown.is_empty(), "{:?}", migrated.unknown);
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&migrated.profile.values),
            BTreeMap::from([("shape.radius".to_owned(), "3px".to_owned())])
        );
        let by_id = ThemeProfile {
            format: 18,
            values: crate::theme_retired::RETIRED
                .iter()
                .map(|(id, _)| ((*id).to_owned(), "0".to_owned()))
                .collect(),
            ..profile
        };
        let migrated = migrate_profile(by_id).unwrap();
        assert!(migrated.unknown.is_empty(), "{:?}", migrated.unknown);
        let rest = crate::theme_bar_border::without_former_defaults(&migrated.profile.values);
        assert!(rest.is_empty(), "{rest:?}");
    }

    /// A `.gloof-theme` shared before format 14 imports without the popup motion it carried.
    #[test]
    fn a_v13_import_loses_its_popup_motion() {
        let body = "format = 13
id = \"shared\"
name = \"Shared\"
version = \"1.0.0\"

[values]
\"surfaces.common.animation.exit.duration\" = \"90ms\"
\"surfaces.overlay.animation.enter.preset\" = \"popup-enter-fade\"
\"shape.radius\" = \"3px\"
";
        let profile = ThemeLibrary::decode_import(body).unwrap();
        assert_eq!(profile.format, FORMAT_VERSION);
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&profile.values),
            BTreeMap::from([("shape.radius".to_owned(), "3px".to_owned())])
        );
        // Already at format 14: nothing to migrate, and nothing carries those keys any more.
        let migrated = migrate_profile(profile.clone()).unwrap();
        assert_eq!(migrated.profile, profile);
        assert!(migrated.surface_motion.is_empty());
    }

    /// Format 11 → 12: the Bar's module chips move from
    /// `bar.chips.*` to the base every module type inherits from, `modules.common.chip.*`
    /// (`text-color` becomes `text.color`, `inset` becomes `size.inset`), and the glass under the
    /// chips to `bar.background.islands`. A stored Theme and a stored layer follow their former
    /// ids, keys and `{former.id}` references alike, with a `.v11.bak` backup; reopening is a
    /// no-op. The colours already carry their alpha (format 11): nothing is folded again.
    #[test]
    fn migration_v11_to_v12_moves_the_bar_chips_to_the_common_modules() {
        let root = root("v11-to-v12-module-chips");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        let state = "format = 11
active_theme = \"legacy-v11\"
active_layers = [\"chips-layer\"]
";
        fs::write(&state_path, state).unwrap();
        let layer_path = profile_path(&root, "chips-layer");
        let profile_path = profile_path(&root, "legacy-v11");
        let profile = "format = 11
id = \"legacy-v11\"
name = \"Legacy v11\"
version = \"1.0.0\"

[values]
\"bar.chips.enabled\" = \"1\"
\"bar.chips.islands\" = \"1\"
\"bar.chips.inset\" = \"2px\"
\"bar.chips.text-color\" = \"{palette.plane.bg}\"
\"bar.chips.radius\" = \"{bar.chips.inset}\"
\"bar.chips.background.color\" = \"#31324433\"
\"bar.frame.padding.left\" = \"8px\"
";
        fs::write(&profile_path, profile).unwrap();
        let layer_doc = "format = 11
id = \"chips-layer\"
name = \"Chips layer\"
version = \"1.0.0\"
kind = \"layer\"

[values]
\"bar.chips.shadow.y\" = \"0px\"
\"bar.chips.shadow.color\" = \"color-mix(in srgb, {palette.primary.500} calc({material.shadow-opacity} * 100%), transparent)\"
";
        fs::write(&layer_path, layer_doc).unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated = library.profile("legacy-v11").unwrap();
        assert_eq!(migrated.format, FORMAT_VERSION);
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&migrated.values),
            BTreeMap::from([
                ("modules.common.chip.enabled".to_owned(), "1".to_owned()),
                ("bar.background.islands".to_owned(), "1".to_owned()),
                (
                    "modules.common.chip.size.inset".to_owned(),
                    "2px".to_owned()
                ),
                (
                    "modules.common.chip.text.color".to_owned(),
                    "{palette.plane.bg}".to_owned()
                ),
                (
                    "modules.common.chip.radius".to_owned(),
                    "{modules.common.chip.size.inset}".to_owned()
                ),
                (
                    "modules.common.chip.background.color".to_owned(),
                    "#31324433".to_owned()
                ),
                ("bar.frame.padding.left".to_owned(), "8px".to_owned()),
            ])
        );
        let layer = library.profile("chips-layer").unwrap();
        assert_eq!(
            layer.values,
            BTreeMap::from([
                ("modules.common.chip.shadow.y".to_owned(), "0px".to_owned()),
                (
                    "modules.common.chip.shadow.color".to_owned(),
                    "color-mix(in srgb, {palette.primary.500} calc({material.shadow-opacity} * 100%), transparent)"
                        .to_owned()
                ),
            ])
        );

        assert!(
            fs::read_to_string(&state_path)
                .unwrap()
                .contains(&format!("format = {FORMAT_VERSION}"))
        );
        assert_eq!(
            fs::read_to_string(state_path.with_extension("toml.v11.bak")).unwrap(),
            state
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v11.bak")).unwrap(),
            profile
        );
        assert_eq!(
            fs::read_to_string(layer_path.with_extension("toml.v11.bak")).unwrap(),
            layer_doc
        );

        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(
            reopened.profile("legacy-v11").unwrap().values,
            migrated.values
        );
        assert_eq!(
            reopened.profile("chips-layer").unwrap().values,
            layer.values
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Format 10 → 12 in one pass: the chip opacities that format 11 removed are folded
    /// into the alpha of their colours, and those colours land on the common chip. A literal
    /// keeps its notation, a reference takes the "token · alpha" form, an opacity alone fades the
    /// colour the document inherited, and an opacity that is a reference becomes a linked alpha.
    /// The library keeps a `.v10.bak` backup, and no `bar.chips.*` key is left.
    #[test]
    fn migration_v10_to_v12_folds_the_chip_opacities_into_the_common_chip_colours() {
        let root = root("v10-to-v12-chip-opacities");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        let state = "format = 10
active_theme = \"legacy-v10\"
";
        fs::write(&state_path, state).unwrap();
        let profile_path = profile_path(&root, "legacy-v10");
        let profile = "format = 10
id = \"legacy-v10\"
name = \"Legacy v10\"
version = \"1.0.0\"

[values]
\"bar.chips.enabled\" = \"1\"
\"bar.chips.background.color\" = \"#313244\"
\"bar.chips.background.opacity\" = \"0.2\"
\"bar.chips.border.color\" = \"{palette.plane.surface}\"
\"bar.chips.border.opacity\" = \"0.5\"
\"bar.chips.shadow.opacity\" = \"{material.shadow-opacity}\"
";
        fs::write(&profile_path, profile).unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated = library.profile("legacy-v10").unwrap();
        assert_eq!(migrated.format, FORMAT_VERSION);
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&migrated.values),
            BTreeMap::from([
                ("modules.common.chip.enabled".to_owned(), "1".to_owned()),
                (
                    "modules.common.chip.background.color".to_owned(),
                    "#31324433".to_owned()
                ),
                (
                    "modules.common.chip.border.color".to_owned(),
                    "color-mix(in srgb, {palette.plane.surface} 50%, transparent)".to_owned()
                ),
                (
                    "modules.common.chip.shadow.color".to_owned(),
                    "color-mix(in srgb, #000000 calc({material.shadow-opacity} * 100%), transparent)"
                        .to_owned()
                ),
            ])
        );
        assert!(
            !migrated
                .values
                .keys()
                .any(|key| key.starts_with("bar.chips")),
            "{:?}",
            migrated.values
        );
        assert!(
            fs::read_to_string(&state_path)
                .unwrap()
                .contains(&format!("format = {FORMAT_VERSION}"))
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v10.bak")).unwrap(),
            profile
        );
        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(
            reopened.profile("legacy-v10").unwrap().values,
            migrated.values
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Format 8 → 12 in one pass: the pre-format-9 `bar.modules.pill.*` ids reach the common
    /// modules too, and a chip key of a type is left alone (it was never a former id).
    #[test]
    fn migration_reaches_the_common_chip_from_the_pre_format_9_pill_ids() {
        let mut profile = padding_profile(
            ThemeProfileKind::Base,
            &[
                ("bar.modules.pill.enabled", "1"),
                ("bar.modules.pill.islands", "1"),
                ("bar.modules.pill.text-color", "{palette.plane.bg}"),
                ("modules.cpu.chip.background.color", "#112233"),
            ],
        );
        profile.format = 8;
        let (migrated, unknown, _) = migrate_profile_to_current(profile).unwrap();
        assert!(unknown.is_empty(), "{unknown:?}");
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&migrated.values),
            BTreeMap::from([
                ("modules.common.chip.enabled".to_owned(), "1".to_owned()),
                ("bar.background.islands".to_owned(), "1".to_owned()),
                (
                    "modules.common.chip.text.color".to_owned(),
                    "{palette.plane.bg}".to_owned()
                ),
                (
                    "modules.cpu.chip.background.color".to_owned(),
                    "#112233".to_owned()
                ),
            ])
        );
        assert_eq!(migrated.format, FORMAT_VERSION);
    }

    fn padding_profile(kind: ThemeProfileKind, values: &[(&str, &str)]) -> ThemeProfile {
        ThemeProfile {
            format: 9,
            id: "padding".to_owned(),
            name: "Padding".to_owned(),
            version: "1.0.0".to_owned(),
            kind,
            author: None,
            description: None,
            provenance: None,
            values: values
                .iter()
                .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn dock_padding_shorthand_follows_the_css_value_count() {
        let sides = |raw: &str| expand_box_shorthand(raw).map(|sides| sides.join(" "));
        assert_eq!(sides("5px").as_deref(), Some("5px 5px 5px 5px"));
        assert_eq!(sides("4px 12px").as_deref(), Some("4px 12px 4px 12px"));
        assert_eq!(sides("1px 2px 3px").as_deref(), Some("1px 2px 3px 2px"));
        assert_eq!(
            sides(" 1px  2px 3px 4px ").as_deref(),
            Some("1px 2px 3px 4px")
        );
        assert_eq!(
            sides("{shape.radius}").as_deref(),
            Some("{shape.radius} {shape.radius} {shape.radius} {shape.radius}")
        );
        for unusable in [
            "",
            "unset",
            "UNSET",
            "initial",
            "1px 2px 3px 4px 5px",
            "calc(1px + 2px)",
        ] {
            assert_eq!(sides(unusable), None, "{unusable:?}");
        }
    }

    #[test]
    fn dock_padding_shorthand_edge_cases() {
        // A base Theme drops a side that equals the registry default (top 4px, right 12px).
        let mut base = padding_profile(
            ThemeProfileKind::Base,
            &[("dock.frame.padding.all", "4px 12px")],
        );
        assert_eq!(
            migrate_dock_padding_shorthand(&mut base).as_deref(),
            Some("4px 12px")
        );
        assert!(base.values.is_empty(), "{:?}", base.values);

        // `unset` has nothing to expand: the key just goes away.
        let mut unset = padding_profile(
            ThemeProfileKind::Base,
            &[
                ("dock.frame.padding.all", "unset"),
                ("dock.frame.margin.bottom", "5px"),
            ],
        );
        assert_eq!(migrate_dock_padding_shorthand(&mut unset), None);
        assert_eq!(
            unset.values,
            BTreeMap::from([("dock.frame.margin.bottom".to_owned(), "5px".to_owned())])
        );

        // A layer that would be left empty keeps the inert key rather than failing validation.
        let mut layer = padding_profile(
            ThemeProfileKind::Layer,
            &[("dock.frame.padding.all", "unset")],
        );
        assert_eq!(migrate_dock_padding_shorthand(&mut layer), None);
        assert_eq!(layer.values.len(), 1);
        layer.format = FORMAT_VERSION;
        validate_profile(&layer).unwrap();

        // Nothing to do without the shorthand.
        let mut untouched =
            padding_profile(ThemeProfileKind::Base, &[("dock.frame.padding.top", "9px")]);
        assert_eq!(migrate_dock_padding_shorthand(&mut untouched), None);
        assert_eq!(untouched.values.len(), 1);
    }

    /// A format 3 document keyed by CSS name: `--dock-pad` no longer names a parameter, yet it is
    /// expanded onto the sides (translated from their own CSS names) and left out of the loss
    /// report.
    #[test]
    fn a_format_3_dock_pad_is_expanded_and_not_reported_as_unknown() {
        let profile = ThemeProfile {
            format: 3,
            ..padding_profile(
                ThemeProfileKind::Base,
                &[("--dock-pad", "6px 20px"), ("--dock-padding-top", "9px")],
            )
        };
        let (migrated, unknown, _) = migrate_profile_to_current(profile).unwrap();
        assert!(unknown.is_empty(), "{unknown:?}");
        assert_eq!(migrated.format, FORMAT_VERSION);
        assert_eq!(
            crate::theme_bar_border::without_former_defaults(&migrated.values),
            BTreeMap::from([
                ("dock.frame.padding.top".to_owned(), "6px".to_owned()),
                ("dock.frame.padding.right".to_owned(), "20px".to_owned()),
                ("dock.frame.padding.bottom".to_owned(), "6px".to_owned()),
                ("dock.frame.padding.left".to_owned(), "20px".to_owned()),
            ])
        );
    }

    /// No bundled Theme, bundled layer or shipped layer mod keeps a raw CSS reference
    /// (`var(--alias)`): every value they carry is a literal or a canonical `{id}` reference to a real
    /// registry id, which is what the editor shows as « ↖ Palette · Background ».
    #[test]
    fn no_bundled_theme_or_layer_carries_a_raw_css_reference() {
        let registry = loof_style::registry::Registry;
        let mut offenders = Vec::new();
        let mut check = |origin: &str, id: &str, value: &str| {
            // A shipped document is written under live ids only: a renamed one would
            // only be migrated at the first load, and the editor would not find its row.
            if registry.param(id).is_none() {
                offenders.push(format!("{origin}: `{id}` is not a live registry id"));
            }
            if value.contains("var(--") {
                offenders.push(format!("{origin}: {id} = {value}"));
            }
            for target in value
                .split('{')
                .skip(1)
                .filter_map(|rest| rest.split('}').next())
            {
                if registry.param(target).is_none() {
                    offenders.push(format!("{origin}: {id} refers to unknown `{target}`"));
                }
            }
        };
        for preset in BUNDLED_THEME_PRESETS {
            for (id, value) in preset.colors {
                check(preset.id, id, value);
            }
        }
        for (id, value) in GLOOF_THEME_OVERRIDES {
            check("gloof", id, value);
        }
        for layer in BUNDLED_THEME_LAYERS {
            for (id, value) in layer.values {
                check(layer.id, id, value);
            }
        }
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for mod_path in [
            "mods/dock-primary-frame/dock-primary-frame.gloof-theme",
            "mods/separator-appearance/separator-appearance.gloof-theme",
        ] {
            let body = fs::read_to_string(repo_root.join(mod_path)).unwrap();
            let profile: ThemeProfile = toml::from_str(&body).unwrap();
            for (id, value) in &profile.values {
                check(mod_path, id, value);
            }
        }
        assert!(offenders.is_empty(), "{offenders:#?}");
    }

    /// Format 4 → 5: a `use-bar-settings = "1"` link promotes the Bar's
    /// currently-resolved icon values onto the common `modules.applications.icons.*` node and
    /// drops any Dock-specific override of the same fields, so the Dock keeps rendering exactly
    /// what the Bar was already showing once the runtime toggle disappears. The retired key itself
    /// is always removed, and a field the Bar never overrode still resolves correctly through the
    /// registry default (`enabled`'s "0", here) rather than through some stale Dock/Bar copy.
    #[test]
    fn migration_v4_to_v5_promotes_the_linked_bar_icons_onto_the_common_node_and_is_idempotent() {
        let root = root("v4-to-v5-use-bar-settings-linked");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        let state = "format = 4\nactive_theme = \"legacy-v4\"\n";
        fs::write(&state_path, state).unwrap();
        let profile_path = profile_path(&root, "legacy-v4");
        let profile = "format = 4\nid = \"legacy-v4\"\nname = \"Legacy v4\"\nversion = \"1.0.0\"\n\n[values]\n\"dock.modules.applications.icons.use-bar-settings\" = \"1\"\n\"bar.modules.applications.icons.tint-color\" = \"#ff0000\"\n\"dock.modules.applications.icons.tint-color\" = \"#00ff00\"\n";
        fs::write(&profile_path, profile).unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated = library.profile("legacy-v4").unwrap();
        assert_eq!(migrated.format, FORMAT_VERSION);
        assert!(
            !migrated
                .values
                .contains_key("dock.modules.applications.icons.use-bar-settings")
        );
        // Promoted from the Bar's own override onto the common node, which format 17 hands
        // to both objects: the Bar and the Dock show the Bar's colour, as the link did.
        for object in ["bar", "dock"] {
            assert_eq!(
                migrated.values[&format!("{object}.app-icons.tint-color")],
                "#ff0000",
                "{object}"
            );
        }
        assert!(
            !migrated
                .values
                .contains_key("modules.applications.icons.tint-color")
        );
        assert!(
            !migrated
                .values
                .contains_key("bar.modules.applications.icons.tint-color")
        );
        // The Dock's now-irrelevant override is dropped — it purely inherits the common now.
        assert!(
            !migrated
                .values
                .contains_key("dock.modules.applications.icons.tint-color")
        );
        // A field the Bar never overrode gets promoted at its own registry default (bool "0"),
        // which is then equally redundant and stripped — it still resolves correctly through the
        // registry default, never through some stale copy.
        assert!(
            !migrated
                .values
                .contains_key("modules.applications.icons.enabled")
        );
        assert!(
            fs::read_to_string(&state_path)
                .unwrap()
                .contains(&format!("format = {FORMAT_VERSION}"))
        );
        assert_eq!(
            fs::read_to_string(profile_path.with_extension("toml.v4.bak")).unwrap(),
            profile
        );

        // Idempotence: reopening an already-format-5 library changes nothing further.
        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(
            reopened.profile("legacy-v4").unwrap().values,
            migrated.values
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// The `use-bar-settings = "0"` (or absent, its default) side of the same 4 → 5 migration: the
    /// Dock was already reading its own tokens, so nothing about their values needs to change —
    /// only the retired key itself disappears.
    #[test]
    fn migration_v4_to_v5_leaves_unlinked_dock_icon_overrides_untouched() {
        let root = root("v4-to-v5-use-bar-settings-unlinked");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        fs::write(&state_path, "format = 4\nactive_theme = \"legacy-v4\"\n").unwrap();
        let profile_path = profile_path(&root, "legacy-v4");
        let profile = "format = 4\nid = \"legacy-v4\"\nname = \"Legacy v4\"\nversion = \"1.0.0\"\n\n[values]\n\"dock.modules.applications.icons.use-bar-settings\" = \"0\"\n\"dock.modules.applications.icons.tint-color\" = \"#00ff00\"\n";
        fs::write(&profile_path, profile).unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated = library.profile("legacy-v4").unwrap();
        assert!(
            !migrated
                .values
                .contains_key("dock.modules.applications.icons.use-bar-settings")
        );
        // Format 17: the Dock's own value is the Dock's treatment now.
        assert_eq!(migrated.values["dock.app-icons.tint-color"], "#00ff00");
        for gone in [
            "dock.modules.applications.icons.tint-color",
            "modules.applications.icons.tint-color",
            "bar.app-icons.tint-color",
        ] {
            assert!(!migrated.values.contains_key(gone), "{gone}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    /// Format 17: what a Theme set for Applications becomes the treatment of each object.
    /// The value of an object's Applications wins over the common one, a link to the common one is
    /// read through, an object value already there is kept, the idle opacity (Applications' alone)
    /// stays, and the keys of Applications go.
    #[test]
    fn migration_v17_moves_the_icon_treatment_of_applications_to_the_objects() {
        let mut values: BTreeMap<String, String> = [
            ("modules.applications.icons.tint", "30"),
            ("modules.applications.icons.saturation", "70"),
            ("bar.modules.applications.icons.tint", "37"),
            (
                "dock.modules.applications.icons.saturation",
                "{modules.applications.icons.saturation}",
            ),
            ("modules.applications.adaptive-icon-contrast.enabled", "0"),
            ("dock.modules.applications.icons.contrast", "80"),
            ("dock.app-icons.contrast", "90"),
            ("modules.applications.icons.idle-opacity", "0.6"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
        let moved = migrate_icon_treatment_to_objects(&mut values);
        let expected: BTreeMap<String, String> = [
            ("bar.app-icons.tint", "37"),
            ("dock.app-icons.tint", "30"),
            ("bar.app-icons.saturation", "70"),
            ("dock.app-icons.saturation", "70"),
            ("bar.adaptive-icon-contrast.enabled", "0"),
            ("dock.adaptive-icon-contrast.enabled", "0"),
            ("dock.app-icons.contrast", "90"),
            ("modules.applications.icons.idle-opacity", "0.6"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
        assert_eq!(values, expected);
        assert_eq!(moved, 6);
        // Twice is once.
        assert_eq!(migrate_icon_treatment_to_objects(&mut values), 0);
        assert_eq!(values, expected);
    }

    /// An unresolvable legacy CSS name (no registry alias) is kept as its own key rather than
    /// dropped, and the migration writes a dated loss-report Markdown file naming it.
    #[test]
    fn migration_keeps_unknown_legacy_keys_and_writes_a_loss_report() {
        let root = root("v3-unknown-key");
        fs::create_dir_all(&root).unwrap();
        let state_path = root.join(STATE_FILE);
        fs::write(&state_path, "format = 3\nactive_theme = \"legacy-v3\"\n").unwrap();
        let profile_path = profile_path(&root, "legacy-v3");
        fs::write(
            &profile_path,
            "format = 3\nid = \"legacy-v3\"\nname = \"Legacy v3\"\nversion = \"1.0.0\"\n\n[values]\n\"--primary-500\" = \"#123456\"\n\"--totally-made-up-token\" = \"1\"\n",
        )
        .unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let migrated = library.profile("legacy-v3").unwrap();
        assert_eq!(migrated.values[id_of("--primary-500")], "#123456");
        assert_eq!(migrated.values["--totally-made-up-token"], "1");

        let report = fs::read_dir(&root)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("migration-v3-to-v4-report-")
            })
            .unwrap_or_else(|| panic!("no migration report written in {}", root.display()));
        let report_body = fs::read_to_string(report.path()).unwrap();
        assert!(report_body.contains("legacy-v3"));
        assert!(report_body.contains("--totally-made-up-token"));
        fs::remove_dir_all(root).unwrap();
    }

    /// Cross-check: every key of the bundled Theme presets and the 2 shipped `.gloof-theme`
    /// layer mods is a real registry id — necessary before the format-4 bump, and kept as a
    /// standing guard against a future preset/mod edit reintroducing a stray CSS name.
    #[test]
    fn every_bundled_preset_and_mod_key_is_a_known_registry_id() {
        let registry = loof_style::registry::Registry;
        for preset in BUNDLED_THEME_PRESETS {
            for (id, _value) in preset.colors {
                assert!(
                    registry.param(id).is_some(),
                    "preset `{}`: `{id}` is not a registry id",
                    preset.id
                );
            }
        }
        for layer in BUNDLED_THEME_LAYERS {
            let values: BTreeMap<String, String> = layer
                .values
                .iter()
                .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
                .collect();
            assert_eq!(
                values.len(),
                layer.values.len(),
                "layer `{}` repeats a key",
                layer.id
            );
            for id in values.keys() {
                assert!(
                    registry.param(id).is_some(),
                    "bundled layer `{}`: `{id}` is not a registry id",
                    layer.id
                );
            }
            assert_eq!(
                strip_redundant_keys(values.clone()).len(),
                values.len(),
                "bundled layer `{}` has a redundant key",
                layer.id
            );
        }
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for mod_path in [
            "mods/dock-primary-frame/dock-primary-frame.gloof-theme",
            "mods/separator-appearance/separator-appearance.gloof-theme",
        ] {
            let body = fs::read_to_string(repo_root.join(mod_path))
                .unwrap_or_else(|error| panic!("{mod_path}: {error}"));
            let profile: ThemeProfile = toml::from_str(&body).unwrap();
            assert_eq!(profile.format, FORMAT_VERSION, "{mod_path}");
            for id in profile.values.keys() {
                assert!(
                    registry.param(id).is_some(),
                    "{mod_path}: `{id}` is not a registry id"
                );
            }
            // The same "real differences" reduction applied to bundled
            // preset color tables also applies to shipped layer mods — a mod's own document must
            // not carry a value that already equals what the id resolves to without it.
            let stripped = strip_redundant_keys(profile.values.clone());
            assert_eq!(
                stripped.len(),
                profile.values.len(),
                "{mod_path} has a redundant key"
            );
        }
    }

    /// The redundant-key reduction keeps an object's icon treatment the editor writes (a real
    /// departure from the registry default), drops a module key that only repeats what it inherits
    /// from its object, and keeps a module key that really differs.
    #[test]
    fn the_reduction_keeps_the_object_icon_key_and_drops_only_repeats() {
        let map = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        for (field, value) in [
            ("tint", "73"),
            ("saturation", "41"),
            ("enabled", "1"),
            ("tint-color", "#ff0000"),
        ] {
            for object in ["bar", "dock"] {
                let own = format!("{object}.app-icons.{field}");
                let applications = format!("{object}.modules.applications.icons.{field}");
                let tray = format!("{object}.modules.tray.icons.{field}");
                let only_object = map(&[(own.as_str(), value)]);
                assert_eq!(
                    strip_redundant_keys(only_object.clone()),
                    only_object,
                    "{own}"
                );
                let only_tray = map(&[(tray.as_str(), value)]);
                assert_eq!(strip_redundant_keys(only_tray.clone()), only_tray, "{tray}");
                let repeats = map(&[
                    (own.as_str(), value),
                    (applications.as_str(), value),
                    (tray.as_str(), value),
                ]);
                assert_eq!(
                    strip_redundant_keys(repeats),
                    map(&[(own.as_str(), value)]),
                    "{object} {field}"
                );
            }
        }
    }

    /// Coordinator follow-up: the same "real differences" reduction applied
    /// to gloof's own table also applies to every one of the `BUNDLED_THEME_PRESETS` — a
    /// standing guard against a future preset edit reintroducing a value that already equals what
    /// the id would resolve to without it. The reduction itself lives in source (each preset's
    /// `colors` table is edited by hand, with the oracle test below as a guide, never applied at
    /// load time — `bundled_theme_profiles()` reads `preset.colors` verbatim), so this test only
    /// DETECTS a regression; it does not fix one.
    #[test]
    fn bundled_theme_presets_contain_no_redundant_color_entry() {
        for preset in BUNDLED_THEME_PRESETS {
            let map: BTreeMap<String, String> = preset
                .colors
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            let stripped = strip_redundant_keys(map.clone());
            assert_eq!(
                stripped.len(),
                map.len(),
                "preset `{}` has a redundant color entry",
                preset.id
            );
        }
    }

    /// The Effects settings a bundled Theme carries are sparse (each differs from the
    /// registry default), valid for their param, and written once.
    #[test]
    fn bundled_theme_effects_settings_are_sparse_and_valid() {
        let registry = loof_style::registry::Registry;
        for preset in BUNDLED_THEME_PRESETS {
            let mut seen = BTreeSet::new();
            for (id, value) in preset
                .colors
                .iter()
                .filter(|(id, _)| id.starts_with("effects."))
            {
                assert!(seen.insert(*id), "preset `{}` repeats `{id}`", preset.id);
                let param = registry.param(id).expect("a registry id");
                assert_ne!(
                    *value, param.default,
                    "preset `{}`: `{id}` repeats the registry default",
                    preset.id
                );
                if let (Ok(own), Ok(default)) = (value.parse::<f64>(), param.default.parse::<f64>())
                {
                    assert!(
                        (own - default).abs() > 1e-9,
                        "preset `{}`: `{id}` repeats the registry default",
                        preset.id
                    );
                }
                crate::settings::validate_theme_token(id, value)
                    .unwrap_or_else(|error| panic!("preset `{}`: {error}", preset.id));
                // A reference reaches the Effect only bare, by a CSS name it knows
                // (`effects::parameter_from_theme`): `var({…})` would stay unresolved text.
                if let Some(reference) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) {
                    assert!(
                        crate::theme_keys::css_name_for_id(reference).is_some(),
                        "preset `{}`: `{id}` refers to `{reference}`, which has no CSS name",
                        preset.id
                    );
                } else {
                    assert!(
                        !value.contains('{'),
                        "preset `{}`: `{id}` holds a reference inside a value",
                        preset.id
                    );
                }
            }
        }
    }

    /// The shipped Themes keep the Dock indicators of the owner's profile.
    #[test]
    fn the_shipped_themes_keep_the_validated_dock_indicators() {
        const P: &str = "dock.modules.applications.indicators.";
        // Nord takes its owner's own indicators (2026-10-15): the gap of the dots and the height of
        // the focus follow the defaults, and the focus is less rounded.
        let nord: BTreeMap<&str, &str> = NORD_THEME_OVERRIDES.iter().copied().collect();
        assert!(!nord.contains_key(format!("{P}counter.dot.gap").as_str()));
        assert!(!nord.contains_key(format!("{P}focus.height").as_str()));
        assert_eq!(nord.get(format!("{P}focus.radius").as_str()), Some(&"2px"));
        // Catppuccin Mocha too (2026-10-19): thin 2px bars sitting 1.5px off the edge, 5px dots.
        let catppuccin: BTreeMap<&str, &str> =
            CATPPUCCIN_MOCHA_THEME_OVERRIDES.iter().copied().collect();
        assert_eq!(
            catppuccin.get(format!("{P}focus.height").as_str()),
            Some(&"2px")
        );
        assert_eq!(
            catppuccin.get(format!("{P}edge-offset").as_str()),
            Some(&"1.5px")
        );
        assert_eq!(
            catppuccin.get(format!("{P}counter.dot.size").as_str()),
            Some(&"5px")
        );
        // Daylight too (2026-11-04): its focus follows the small radius, and its counter sits on the
        // icon at the default along-edge offset.
        let daylight: BTreeMap<&str, &str> = DAYLIGHT_THEME_OVERRIDES.iter().copied().collect();
        assert_eq!(
            daylight.get(format!("{P}focus.radius").as_str()),
            Some(&"{shape.radius-sm}")
        );
        assert_eq!(
            daylight.get(format!("{P}counter.edge-offset").as_str()),
            Some(&"-38px")
        );
        assert!(!daylight.contains_key(format!("{P}counter.along-edge-offset").as_str()));
        // The Themes of the owner's profile ship his indicators as they are:
        // the Gloof counter rides above the icon, Everforest has an 8 px focus on the small radius,
        // and the two Dark 11 Themes follow the defaults.
        let gloof: BTreeMap<&str, &str> = GLOOF_THEME_OVERRIDES.iter().copied().collect();
        assert_eq!(
            gloof.get(format!("{P}counter.along-edge-offset").as_str()),
            Some(&"20px")
        );
        assert_eq!(
            gloof.get(format!("{P}counter.edge-offset").as_str()),
            Some(&"-28px")
        );
        let everforest: BTreeMap<&str, &str> = EVERFOREST_THEME_OVERRIDES.iter().copied().collect();
        assert_eq!(
            everforest.get(format!("{P}focus.height").as_str()),
            Some(&"8px")
        );
    }

    /// Not a test: an oracle for the reduction of the shipped presets, once
    /// done by a script. `#[ignore]`d so normal `cargo test` runs never print anything — run explicitly
    /// via `cargo test -p loof-core --bin loof-core -- --ignored print_redundant_bundled_preset_entries --nocapture`.
    /// Prints one `PRESET-REDUNDANT <preset id>|<key>` line per entry `strip_redundant_keys` would
    /// drop; prints nothing when every preset is already exactly its "real differences" (the
    /// current, checked-in state).
    #[test]
    #[ignore]
    fn print_redundant_bundled_preset_entries() {
        for preset in BUNDLED_THEME_PRESETS {
            let map: BTreeMap<String, String> = preset
                .colors
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            let stripped = strip_redundant_keys(map.clone());
            for key in map.keys() {
                if !stripped.contains_key(key) {
                    eprintln!("PRESET-REDUNDANT {}|{key}", preset.id);
                }
            }
        }
    }

    /// No document, bundled or freshly created, carries a
    /// registry-defaults merge any more — gloof's own stored document is exactly its curated
    /// `GLOOF_THEME_OVERRIDES` table (its "real differences"), and duplicating it ("Create a
    /// Theme from Gloof") starts an empty document rather than a snapshot of every default gloof
    /// happens to also produce.
    #[test]
    fn gloof_stores_only_its_real_differences_and_duplicating_it_starts_empty() {
        let root = root("gloof-sparse");
        let library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        let gloof_values = &library.profile(BASE_THEME_ID).unwrap().values;
        assert_eq!(gloof_values.len(), GLOOF_THEME_OVERRIDES.len());
        for (id, value) in GLOOF_THEME_OVERRIDES {
            assert_eq!(gloof_values.get(*id).map(String::as_str), Some(*value));
        }
        // Duplicating gloof re-derives from its own sparse document (`resolved_profile_values`)
        // then strips anything still redundant — since gloof's own document
        // already IS exactly its real differences, nothing changes: the duplicate starts as a
        // byte-for-byte copy of `GLOOF_THEME_OVERRIDES`, never a dense snapshot of every default.
        let source_values = library.resolved_profile_values(BASE_THEME_ID).unwrap();
        let duplicated = library
            .prepare_duplicate(BASE_THEME_ID, source_values, "My Gloof copy", None)
            .unwrap();
        assert_eq!(duplicated.profile.values.len(), GLOOF_THEME_OVERRIDES.len());
        for (id, value) in GLOOF_THEME_OVERRIDES {
            assert_eq!(
                duplicated.profile.values.get(*id).map(String::as_str),
                Some(*value)
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    /// A brand new Theme (an empty `source_values`, e.g. duplicating a document
    /// that has genuinely nothing to override) starts with an EMPTY document — never a dense
    /// snapshot of the registry's own defaults, which `strip_redundant_keys` on `prepare_duplicate`
    /// would strip right back down to empty anyway (every value in an empty map trivially matches
    /// its own inherited/default value, there being nothing to compare against).
    #[test]
    fn a_brand_new_theme_starts_with_an_empty_document() {
        let root = root("brand-new-theme");
        let library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        let duplicated = library
            .prepare_duplicate(BASE_THEME_ID, BTreeMap::new(), "Blank slate", None)
            .unwrap();
        assert!(duplicated.profile.values.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    /// The copy named in the dialog carries its own description; without one it keeps the
    /// source's, and an empty one is none.
    #[test]
    fn a_duplicate_takes_the_description_it_is_given() {
        let root = root("duplicate-description");
        let library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        let source = library.profile(BASE_THEME_ID).unwrap().description.clone();
        let described = |text: Option<&str>| {
            library
                .prepare_duplicate(BASE_THEME_ID, BTreeMap::new(), "Fjord", text)
                .unwrap()
                .profile
                .description
        };
        assert_eq!(described(Some(" Colder ")).as_deref(), Some("Colder"));
        assert_eq!(described(None), source);
        assert_eq!(described(Some("  ")), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bundled_layers_are_installed_on_a_fresh_library_and_activate_in_order() {
        let root = root("bundled-layers");
        let mut library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        let ids = ["compact-dock", "frosted-dock", "wide-dock"];
        assert_eq!(
            BUNDLED_THEME_LAYERS
                .iter()
                .map(|layer| layer.id)
                .collect::<Vec<_>>(),
            ids
        );
        for (layer, id) in bundled_layer_profiles().iter().zip(ids) {
            assert_eq!(layer.id, id);
            assert_eq!(layer.kind, ThemeProfileKind::Layer);
            assert_eq!(layer.author.as_deref(), Some("gloof"));
            assert_eq!(layer.provenance.as_ref().unwrap().source, "bundled");
            assert!(!layer.name.is_empty() && layer.description.is_some());
            validate_profile(layer).unwrap();
            assert!(library.is_layer(id), "`{id}` is not installed as a layer");
            assert_eq!(library.profile(id).unwrap(), layer);
            assert!(root.join(format!("{id}.toml")).is_file());
        }
        // Not active by default: a layer is opt-in.
        assert!(library.state.active_layers.is_empty());
        // Activating one reaches the composed values; it never turns the base Theme into a layer.
        let activation = library.prepare_layer_toggle("compact-dock", true).unwrap();
        library.write_activation(&activation).unwrap();
        library.publish_activation(activation);
        assert_eq!(library.state.active_layers, ["compact-dock"]);
        assert_eq!(library.active_id(), BASE_THEME_ID);
        let composed = library
            .composed_values(BASE_THEME_ID, &library.state.active_layers)
            .unwrap();
        assert_eq!(composed["dock.items.icon-size"], "28px");
        fs::remove_dir_all(root).unwrap();
    }

    /// Each shipped layer's values reach the Dock's resolved style (what the GPUI host reads),
    /// on top of every bundled base Theme, with `Origin::Theme`.
    #[test]
    fn bundled_layer_values_reach_the_resolved_dock_style() {
        use loof_style::{Origin, Value};
        let root = root("bundled-layers-style");
        let library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        let surface = loof_ipc::SurfaceId::new_public("dock").unwrap();
        let expected: [(&str, &str, Value); 4] = [
            ("compact-dock", "dock.items.icon-size", Value::Length(28.)),
            ("compact-dock", "dock.items.gap", Value::Length(8.)),
            (
                "frosted-dock",
                "dock.background.blur-radius",
                Value::Length(48.),
            ),
            (
                "wide-dock",
                "dock.frame.extent",
                Value::DockExtent(loof_style::DockExtent::Fill),
            ),
        ];
        for preset in BUNDLED_THEME_PRESETS {
            for (layer, id, value) in &expected {
                let composed = library
                    .composed_values(preset.id, &[(*layer).to_owned()])
                    .unwrap();
                let style = crate::style::surface_style(
                    crate::style::Slice::Dock,
                    &crate::style::Sources {
                        theme: Some(&composed),
                        effects: None,
                    },
                    &surface,
                );
                assert_eq!(
                    style.values[*id].value, *value,
                    "{layer} over {}: {id}",
                    preset.id
                );
                // A derived `composed` id is computed from the shape tokens the layer sets.
                if !id.contains("composed") {
                    assert_eq!(style.values[*id].origin, Origin::Theme, "{layer}: {id}");
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_deleted_bundled_layer_stays_deleted_and_an_active_one_cannot_be_deleted() {
        let root = root("bundled-layer-delete");
        let mut library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        let activation = library.prepare_layer_toggle("frosted-dock", true).unwrap();
        library.write_activation(&activation).unwrap();
        library.publish_activation(activation);
        assert!(library.delete_profile("frosted-dock").is_err());
        library.delete_profile("wide-dock").unwrap();
        assert!(library.profile("wide-dock").is_none());
        assert!(!root.join("wide-dock.toml").exists());
        let reopened = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert!(reopened.profile("wide-dock").is_none());
        assert!(reopened.is_layer("compact-dock"));
        assert!(reopened.is_layer("frosted-dock"));
        fs::remove_dir_all(root).unwrap();
    }

    /// Sharp corners and Soft shadows are no longer shipped. A library written by an
    /// earlier version keeps working: an untouched, inactive copy leaves; an active copy and an edited
    /// copy stay, as ordinary layers.
    #[test]
    fn retired_layers_leave_an_old_library_only_when_untouched_and_inactive() {
        let root = root("retired-layers");
        ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        let shipped = |id: &str, edited: bool| {
            let (_, values) = RETIRED_THEME_LAYERS
                .iter()
                .find(|(retired, _)| *retired == id)
                .unwrap();
            let mut values: BTreeMap<String, String> = values
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect();
            if edited {
                values.insert("shape.radius".to_owned(), "2px".to_owned());
            }
            ThemeProfile {
                format: FORMAT_VERSION,
                id: id.to_owned(),
                name: id.to_owned(),
                version: "1.0.0".to_owned(),
                kind: ThemeProfileKind::Layer,
                author: Some(BUNDLED_LAYER_AUTHOR.to_owned()),
                description: Some("Shipped by an earlier version.".to_owned()),
                provenance: Some(ThemeProvenance {
                    source: "bundled".to_owned(),
                    item: Some(BUNDLED_LAYER_AUTHOR.to_owned()),
                }),
                values,
            }
        };
        // An untouched Soft shadows, an edited Sharp corners: both inactive.
        for profile in [
            shipped("soft-shadows", false),
            shipped("sharp-corners", true),
        ] {
            config::write_atomic(
                &profile_path(&root, &profile.id),
                &serialize(&profile).unwrap(),
            )
            .unwrap();
        }
        let reopened = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert!(reopened.profile("soft-shadows").is_none());
        assert!(!root.join("soft-shadows.toml").exists());
        assert!(reopened.is_layer("sharp-corners"), "an edited copy stays");

        // An untouched copy that is active stays, and the composition still loads.
        let profile = shipped("soft-shadows", false);
        config::write_atomic(
            &profile_path(&root, &profile.id),
            &serialize(&profile).unwrap(),
        )
        .unwrap();
        let mut library = reopened;
        library.themes.insert(
            profile.id.clone(),
            StoredTheme {
                revision: String::new(),
                body: serialize(&profile).unwrap(),
                profile,
            },
        );
        let activation = library.prepare_layer_toggle("soft-shadows", true).unwrap();
        library.write_activation(&activation).unwrap();
        library.publish_activation(activation);
        let reopened = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert!(reopened.is_layer("soft-shadows"));
        assert_eq!(reopened.active_layer_ids(), ["soft-shadows"]);
        fs::remove_dir_all(root).unwrap();
    }

    /// A library written before format 11 holds the untouched Soft shadows under its former
    /// ids. The migration rewrites it (the Dock shadow opacity is the alpha of a colour now), and it is
    /// still recognised as the retired shipped layer, and removed when inactive.
    #[test]
    fn a_retired_layer_of_a_format_10_library_is_still_recognised_after_the_migration() {
        let root = root("retired-layer-format-10");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join(STATE_FILE),
            "format = 10
active_theme = \"gloof\"
",
        )
        .unwrap();
        let (_, values) = RETIRED_THEME_LAYERS
            .iter()
            .find(|(retired, _)| *retired == "soft-shadows")
            .unwrap();
        let mut body = String::from(
            "format = 10
id = \"soft-shadows\"
name = \"Soft shadows\"
version = \"1.0.0\"
kind = \"layer\"
author = \"gloof\"

[provenance]
source = \"bundled\"
item = \"gloof\"

[values]
",
        );
        for (key, value) in *values {
            body.push_str(&format!(
                "\"{key}\" = \"{value}\"
"
            ));
        }
        fs::write(root.join("soft-shadows.toml"), &body).unwrap();
        fs::write(
            root.join("gloof.toml"),
            "format = 10
id = \"gloof\"
name = \"Gloof\"
version = \"1.0.0\"

[values]
",
        )
        .unwrap();

        let library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        // Untouched and inactive: it left, after having been migrated and recognised.
        assert!(library.profile("soft-shadows").is_none());
        assert!(!root.join("soft-shadows.toml").exists());
        assert_eq!(
            fs::read_to_string(root.join("soft-shadows.toml.v10.bak")).unwrap(),
            body,
            "the backup of the format 10 document is kept"
        );
        // The migrated form of the table is what the library compares with.
        let migrated = retired_layer_values_migrated(values);
        assert_eq!(migrated["dock.frame.shadow.color"], "rgba(0, 0, 0, 0.35)");
        assert_eq!(migrated["dock.items.shadow.color"], "rgba(0, 0, 0, 0.3)");
        assert!(!migrated.contains_key("dock.frame.shadow-opacity"));
        assert!(!migrated.contains_key("dock.items.shadow.opacity"));
        fs::remove_dir_all(root).unwrap();
    }

    /// "An unquoted dotted key, which would produce
    /// nested tables, is refused at read time with a diagnostic." A dotted, unquoted `[values]` key
    /// nests as a TOML table instead of a string; `ThemeProfile.values: BTreeMap<String, String>`
    /// already can't deserialize a table where it expects a string — this locks that rejection in
    /// and checks the diagnostic points at the offending content.
    #[test]
    fn a_dotted_unquoted_values_key_is_rejected_with_a_diagnostic() {
        let body = "format = 4\nid = \"bad\"\nname = \"Bad\"\nversion = \"1.0.0\"\n\n[values]\ndock.frame.radius = 28\n";
        let error = ThemeLibrary::decode_import(body).unwrap_err();
        assert!(
            error.contains("invalid type") || error.contains("expected a string"),
            "diagnostic not clear enough: {error}"
        );
    }

    /// The GPUI captures (Settings without the core, the host's off-screen Bar and Dock) take
    /// Gloof and Daylight from `tests/fixtures/bundled-themes/<id>.json`, which must be the shipped
    /// presets. `LOOF_BUNDLED_THEME_FIXTURE_REWRITE=1` rewrites them from the presets.
    #[test]
    fn the_capture_documents_are_the_shipped_presets() {
        for id in [BASE_THEME_ID, "daylight"] {
            let profile = bundled_theme_profiles()
                .into_iter()
                .find(|profile| profile.id == id)
                .expect("a shipped preset");
            let document = serde_json::json!({
                "id": profile.id,
                "name": profile.name,
                "values": profile.values,
            });
            let expected = serde_json::to_string_pretty(&document).unwrap() + "\n";
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("tests/fixtures/bundled-themes/{id}.json"));
            if std::env::var_os("LOOF_BUNDLED_THEME_FIXTURE_REWRITE").is_some() {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, &expected).unwrap();
            }
            let written = fs::read_to_string(&path).unwrap_or_default();
            assert_eq!(
                written.replace("\r\n", "\n"),
                expected,
                "{} differs from the preset: LOOF_BUNDLED_THEME_FIXTURE_REWRITE=1 rewrites it",
                path.display()
            );
        }
    }

    #[test]
    fn bundled_presets_have_stable_ids_and_complete_color_projections() {
        let expected = [
            BASE_THEME_ID,
            "daylight",
            "nord",
            "catppuccin-mocha",
            "catppuccin-latte",
            "everforest",
            "windows-11-dark",
            "dark-11-unglassy",
            "vivid-neon",
            "red",
            "windy-glass",
        ];
        let profiles = bundled_theme_profiles();
        assert_eq!(profiles.len(), expected.len());
        for ((profile, preset), expected_id) in
            profiles.iter().zip(BUNDLED_THEME_PRESETS).zip(expected)
        {
            assert_eq!(profile.id, expected_id);
            assert_eq!(profile.provenance.as_ref().unwrap().source, "bundled");
            assert_eq!(profile.values.len(), preset.colors.len());
            for (token, value) in preset.colors {
                assert_eq!(profile.values.get(*token).map(String::as_str), Some(*value));
            }
        }
        let gloof = profiles
            .iter()
            .find(|profile| profile.id == BASE_THEME_ID)
            .unwrap();
        assert_eq!(gloof.values.len(), GLOOF_THEME_OVERRIDES.len());
        assert_eq!(gloof.values[id_of("--separator-width")], "4px");
        assert_eq!(gloof.values[id_of("--material-opacity")], "0.98");
        let nord = profiles
            .iter()
            .find(|profile| profile.id == "nord")
            .unwrap();
        // Was 94 before pruning 5 redundant entries (each equal to what it
        // already resolved to without it) from NORD_THEME_OVERRIDES. Then the merge folded the
        // opacities into their colours: 5 entries fewer, and the glow of the separator (a fully
        // transparent colour, as the default) is one more redundant entry (88).
        // 90 since format 18 wrote the radius of each of the four corners of the Dock.
        // 95 since the Theme motions gave Nord five Effects settings.
        // 102 since format 23 spelt the border of the Bar.
        assert_eq!(NORD_THEME_OVERRIDES.len(), 102);
        assert_eq!(nord.values.len(), NORD_THEME_OVERRIDES.len());
        assert_eq!(nord.values["bar.app-icons.enabled"], "1");
        assert_eq!(nord.values["bar.app-icons.tint-color"], "#eceff4");
        assert_eq!(nord.values["dock.app-icons.tint"], "50");
        assert_eq!(nord.values[id_of("--bar-module-pill-enabled")], "1");
        assert_eq!(nord.values[id_of("--flyout-anchor-gap")], "14px");
        assert_eq!(nord.values[id_of("--open-window-indicator-width")], "16px");
        assert_eq!(
            nord.values[id_of("--window-counter-along-edge-offset")],
            "0px"
        );
        assert_eq!(nord.values[id_of("--window-counter-padding")], "1px");
        assert!(
            !nord
                .values
                .contains_key("dock.modules.applications.icons.use-bar-settings")
        );
        let catppuccin = profiles
            .iter()
            .find(|profile| profile.id == "catppuccin-mocha")
            .unwrap();
        // The owner's Catppuccin profile of 2026-10-19: a translucent blurred Shell, muted accents.
        // 71 before the merge folded four opacities into their colours; 68 since the indicator
        // palette laid its window
        // counter dots in a column; 72 since the icon treatment gave its common icon treatment to
        // the Bar and the
        // Dock, each with its own key; 71 without its highlight opacity.
        // 75 since the Theme motions gave it four Effects settings; 78 since Popup motion 3 spelt
        // its bounce as a component with the end of the zoom and of the fade.
        // 85 since format 23 spelt the border of the Bar.
        assert_eq!(CATPPUCCIN_MOCHA_THEME_OVERRIDES.len(), 85);
        assert_eq!(
            catppuccin.values.len(),
            CATPPUCCIN_MOCHA_THEME_OVERRIDES.len()
        );
        assert_eq!(catppuccin.values[id_of("--material-opacity")], "0.35");
        assert_eq!(catppuccin.values[id_of("--primary-500")], "#585b70");
        assert_eq!(catppuccin.values[id_of("--bar-module-pill-enabled")], "1");
        assert_eq!(catppuccin.values["shell.background.material"], "blur");
        assert!(!catppuccin.values.contains_key(id_of("--dock-gap")));
        let everforest = profiles
            .iter()
            .find(|profile| profile.id == "everforest")
            .unwrap();
        // Was 85 before pruning 2 redundant entries, then the merge folded 8
        // opacities into 4 colours; the Flyout outer gap is gone.
        // It hands its dot gap and edge offset back to the defaults.
        // 81 since format 18: the Dock radius is four keys; 80 without its highlight.
        // 86 since the Theme motions gave it six Effects settings.
        // 93 since format 23 spelt the border of the Bar.
        assert_eq!(EVERFOREST_THEME_OVERRIDES.len(), 93);
        assert_eq!(everforest.values.len(), EVERFOREST_THEME_OVERRIDES.len());
        assert_eq!(everforest.values[id_of("--bg")], "#232a2e");
        assert_eq!(everforest.values[id_of("--primary-500")], "#a7c080");
        assert_eq!(everforest.values[id_of("--info")], "#7fbbb3");
        assert_eq!(
            everforest.values[id_of("--border")],
            "{palette.primary.700}"
        );
        assert_eq!(everforest.values[id_of("--material-opacity")], "0.5");
        assert_eq!(everforest.values[id_of("--dock-gap")], "20px");
        assert_eq!(everforest.values["bar.app-icons.grayscale"], "100");
        assert_eq!(
            everforest.values[id_of("--shell-background-material")],
            "blur"
        );
        assert_eq!(
            everforest.values[id_of("--shell-background-blur-radius")],
            "3.75px"
        );
        assert_eq!(everforest.values[id_of("--flyout-max-width")], "480px");
        assert_eq!(
            everforest.values[id_of("--window-counter-along-edge-offset")],
            "0px"
        );
        let windows = profiles
            .iter()
            .find(|profile| profile.id == "windows-11-dark")
            .unwrap();
        assert_eq!(windows.name, "Dark 11 Glassy");
        // The owner's profile of 2026-12-30 hands the Bar's background and the Dock's blur
        // back to the shared Shell.
        assert_eq!(WINDOWS_11_DARK_THEME_OVERRIDES.len(), 68);
        assert_eq!(windows.values.len(), WINDOWS_11_DARK_THEME_OVERRIDES.len());
        assert_eq!(windows.values[id_of("--shell-background-material")], "blur");
        assert_eq!(
            windows.values[id_of("--shell-background-blur-radius")],
            "9px"
        );
        // The Bar and the Dock take the material, the tint and the blur of the shared Shell.
        for inherited in [
            "--bar-background-material",
            "--bar-background-color",
            "--bar-background-blur-radius",
            "--dock-background-blur-radius",
        ] {
            assert!(
                !windows.values.contains_key(id_of(inherited)),
                "{inherited}"
            );
        }
        // `--bar-module-pill-enabled: "0"` was pruned as redundant — it
        // already resolved to exactly that without the explicit key.
        assert!(
            !windows
                .values
                .contains_key(id_of("--bar-module-pill-enabled"))
        );
        assert_eq!(
            windows.values[id_of("--popup-surface-background-material")],
            "acrylic"
        );
        for corner in ["top-left", "top-right", "bottom-right", "bottom-left"] {
            assert_eq!(
                windows.values[&format!("dock.frame.radius.{corner}")],
                "{shape.radius-sm}",
                "{corner}"
            );
        }
        let unglassy = profiles
            .iter()
            .find(|profile| profile.id == "dark-11-unglassy")
            .unwrap();
        assert_eq!(unglassy.name, "Dark 11 Unglassy");
        // Was 96 before pruning 7 redundant entries (92), then the merge folded
        // 11 opacities into colours (86), then the Flyout outer gap went (85).
        // It hands three Dock indicator values back to the defaults.
        // 94 since format 18: the Dock radius, the Dock border width and the border width of
        // the Flyouts and of the Panels are four keys each; 93 without its highlight.
        // 98 since the Theme motions gave it five Effects settings.
        // 105 since format 23 spelt the border of the Bar.
        assert_eq!(DARK_11_UNGLASSY_THEME_OVERRIDES.len(), 105);
        assert_eq!(
            unglassy.values.len(),
            DARK_11_UNGLASSY_THEME_OVERRIDES.len()
        );
        assert_eq!(unglassy.values[id_of("--shell-background-material")], "off");
        // `surfaces.common.background.material: "off"` was pruned as
        // redundant — it already resolved to exactly that (via `shell.background.material`'s own
        // "off" above) without the explicit key.
        assert!(
            !unglassy
                .values
                .contains_key(id_of("--popup-surface-background-material"))
        );
        // Frame blurs merged into the Background radii (theme.css v68), at equal value.
        assert_eq!(
            unglassy.values[id_of("--dock-background-blur-radius")],
            "0px"
        );
        assert_eq!(
            unglassy.values[id_of("--flyout-background-blur-radius")],
            "0px"
        );
        assert_eq!(
            windows.values[id_of("--flyout-background-blur-radius")],
            "0px"
        );
        assert_eq!(catppuccin.values["shell.background.blur-radius"], "11.25px");
        for profile in &profiles {
            for retired in [
                "--dock-frame-blur",
                "--flyout-blur",
                "--panel-blur",
                "--overlay-blur",
            ] {
                // A removed token never has an alias in the registry: absent by construction, under
                // its former CSS name as under any id whatsoever.
                assert!(!profile.values.contains_key(retired), "{}", profile.id);
            }
        }
        assert_eq!(unglassy.values[id_of("--dock-item-padding")], "6px");
        assert_eq!(unglassy.values[id_of("--bar-module-pill-enabled")], "1");
        assert!(!profiles.iter().any(|profile| profile.id == "gruvbox-dark"));
    }

    /// `gloof` is the user's like any other Theme; the core no longer rewrites it when
    /// it starts, whatever it holds.
    #[test]
    fn the_old_description_of_gloof_is_replaced_once_and_a_written_one_stays() {
        let root = root("gloof-description");
        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let mut gloof = library.profile(BASE_THEME_ID).unwrap().clone();
        gloof.description = Some(OLD_GLOOF_DESCRIPTION.to_owned());
        let path = profile_path(&root, BASE_THEME_ID);
        config::write_atomic(&path, &serialize(&gloof).unwrap()).unwrap();
        drop(library);

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#000000")).unwrap();
        assert_eq!(
            library
                .profile(BASE_THEME_ID)
                .unwrap()
                .description
                .as_deref(),
            Some(GLOOF_DESCRIPTION)
        );
        drop(library);

        gloof.description = Some("My own words".to_owned());
        config::write_atomic(&path, &serialize(&gloof).unwrap()).unwrap();
        let library = ThemeLibrary::open_or_seed(root.clone(), values("#000000")).unwrap();
        assert_eq!(
            library
                .profile(BASE_THEME_ID)
                .unwrap()
                .description
                .as_deref(),
            Some("My own words")
        );
    }

    #[test]
    fn gloof_is_not_rewritten_at_startup() {
        let root = root("gloof-kept");
        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert_eq!(library.active_id(), "my-theme");

        let mut edited_gloof = library.profile(BASE_THEME_ID).unwrap().clone();
        edited_gloof.values.clear();
        edited_gloof
            .values
            .insert(id_of("--primary-500").to_owned(), "#abcdef".to_owned());
        let edited_body = serialize(&edited_gloof).unwrap();
        config::write_atomic(&profile_path(&root, BASE_THEME_ID), &edited_body).unwrap();
        drop(library);

        let library = ThemeLibrary::open_or_seed(root.clone(), values("#000000")).unwrap();
        assert_eq!(library.active_id(), "my-theme");
        assert_eq!(
            library.profile(BASE_THEME_ID).unwrap().values,
            edited_gloof.values,
            "an edited `gloof` is read as it is"
        );
        assert_eq!(
            fs::read_to_string(profile_path(&root, BASE_THEME_ID)).unwrap(),
            edited_body,
            "and left as it is on disk"
        );
        // Not an update either: the reference of the first start is the shipped document, and the
        // shipped document did not change.
        assert!(library.update_for(BASE_THEME_ID).is_none());
        fs::remove_dir_all(root).unwrap();
    }

    /// `gloof` edits and restores like the other shipped Themes, keeps its name, and is
    /// the only Theme that never goes.
    #[test]
    fn gloof_is_edited_and_restored_like_the_others_but_keeps_its_name_and_stays() {
        let root = root("gloof-editable");
        let mut library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let edited = library
            .prepare_update(BASE_THEME_ID, None, None, None, values("#123456"), false)
            .unwrap();
        library.write_profile(&edited).unwrap();
        library.publish_profile(edited);
        assert_eq!(
            library.profile(BASE_THEME_ID).unwrap().values[id_of("--primary-500")],
            "#123456"
        );
        // The same name is no rename; another one is refused.
        assert!(
            library
                .prepare_update(
                    BASE_THEME_ID,
                    None,
                    Some("Gloof"),
                    None,
                    values("#123456"),
                    false
                )
                .is_ok()
        );
        assert!(
            library
                .prepare_update(
                    BASE_THEME_ID,
                    None,
                    Some("Mine"),
                    None,
                    values("#123456"),
                    false
                )
                .unwrap_err()
                .contains("keeps its name")
        );
        let snapshot = library.snapshot(&BTreeMap::new(), "sha256:active");
        let gloof = snapshot["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == BASE_THEME_ID)
            .unwrap();
        assert_eq!(gloof["undeletable"], true);
        assert_eq!(gloof["deletable"], false);
        assert!(gloof.get("protected").is_none());
        assert!(
            library
                .delete_profile(BASE_THEME_ID)
                .unwrap_err()
                .contains("cannot be deleted")
        );
        // Restore original: gloof has one.
        let restored = library.prepare_restore(BASE_THEME_ID).unwrap();
        assert_eq!(
            restored.profile.values,
            strip_redundant_keys(
                GLOOF_THEME_OVERRIDES
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                    .collect()
            )
        );
        fs::remove_dir_all(root).unwrap();
    }

    // -- Removing what ships, and the updates to it --------------------------------------

    /// The shipped documents of a "next version" of gloof: `daylight` at 1.1.0 with another
    /// `palette.primary.500`, a new `palette.primary.600`... and `compact-dock` at 1.1.0 with a
    /// wider gap.
    /// What Daylight ships for `key`, so that these tests follow its values.
    fn daylight_value(key: &str) -> String {
        shipped_documents()
            .into_iter()
            .find(|document| document.id == "daylight")
            .and_then(|document| document.values.get(key).cloned())
            .expect("Daylight ships this key")
    }

    fn next_shipped() -> Vec<ThemeProfile> {
        let mut documents = shipped_documents();
        for document in &mut documents {
            match document.id.as_str() {
                "daylight" => {
                    document.version = "1.1.0".to_owned();
                    document
                        .values
                        .insert("palette.primary.500".to_owned(), "#112233".to_owned());
                    document
                        .values
                        .insert("palette.primary.600".to_owned(), "#445566".to_owned());
                }
                "compact-dock" => {
                    document.version = "1.1.0".to_owned();
                    document
                        .values
                        .insert("dock.items.gap".to_owned(), "10px".to_owned());
                }
                _ => {}
            }
        }
        documents
    }

    fn reference_file(root: &Path, id: &str) -> Option<ThemeProfile> {
        fs::read_to_string(reference_path(root, id))
            .ok()
            .map(|body| toml::from_str(&body).unwrap())
    }

    fn save_profile(library: &mut ThemeLibrary, prepared: PreparedThemeProfile) {
        library.write_profile(&prepared).unwrap();
        library.publish_profile(prepared);
    }

    #[test]
    fn the_first_start_gives_every_shipped_document_a_reference_and_no_update() {
        let root = root("references-first-start");
        let library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        for document in shipped_documents() {
            assert_eq!(
                reference_file(&root, &document.id).as_ref(),
                Some(&document),
                "{}",
                document.id
            );
            assert!(
                library.update_for(&document.id).is_none(),
                "{}",
                document.id
            );
        }
        // The references are not Themes: the library reads files, not that directory.
        let reopened = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert_eq!(reopened.profile_ids(), library.profile_ids());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_library_from_before_the_references_gets_them_without_a_question() {
        let root = root("references-migration");
        drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
        // An install of an older version: no `shipped/`, and a Theme the user had edited.
        fs::remove_dir_all(root.join(REFERENCE_DIR)).unwrap();
        let mut library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), shipped_documents())
                .unwrap();
        let edited = library
            .prepare_update(
                "daylight",
                None,
                None,
                None,
                BTreeMap::from([("palette.primary.500".to_owned(), "#abcdef".to_owned())]),
                false,
            )
            .unwrap();
        save_profile(&mut library, edited);
        drop(library);
        fs::remove_dir_all(root.join(REFERENCE_DIR)).unwrap();
        // The next version ships another document: the reference of the migration is the one
        // shipped *now*, so nothing is waiting, whatever the user has.
        let library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), next_shipped())
                .unwrap();
        assert!(library.update_for("daylight").is_none());
        assert!(library.update_for("compact-dock").is_none());
        assert_eq!(
            reference_file(&root, "daylight").unwrap().version,
            "1.1.0",
            "the reference is the shipped document of the moment"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_shipped_document_that_differs_from_its_reference_is_an_update_nothing_applies() {
        let root = root("update-detected");
        drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
        let before = fs::read_to_string(profile_path(&root, "daylight")).unwrap();
        let library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), next_shipped())
                .unwrap();
        let update = library.update_for("daylight").expect("an update waits");
        assert_eq!(
            (update.from.as_str(), update.to.as_str()),
            ("1.0.0", "1.1.0")
        );
        assert_eq!(
            update
                .diff
                .changes
                .iter()
                .map(|change| (
                    change.key.as_str(),
                    change.before.as_deref(),
                    change.after.as_deref()
                ))
                .collect::<Vec<_>>(),
            vec![
                (
                    "palette.primary.500",
                    Some(daylight_value("palette.primary.500").as_str()),
                    Some("#112233")
                ),
                (
                    "palette.primary.600",
                    Some(daylight_value("palette.primary.600").as_str()),
                    Some("#445566")
                ),
            ]
        );
        assert!(update.diff.kept.is_empty());
        // Nothing changed by itself: the document, the reference.
        assert_eq!(
            fs::read_to_string(profile_path(&root, "daylight")).unwrap(),
            before
        );
        assert_eq!(reference_file(&root, "daylight").unwrap().version, "1.0.0");
        // A layer is the same story; a Theme that did not change has none.
        assert!(library.update_for("compact-dock").is_some());
        assert!(library.update_for("nord").is_none());
        // The snapshot says it, with versions and values.
        let snapshot = library.snapshot(&BTreeMap::new(), "sha256:active");
        let daylight = snapshot["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "daylight")
            .unwrap();
        assert_eq!(daylight["update"]["from"], "1.0.0");
        assert_eq!(daylight["update"]["to"], "1.1.0");
        assert_eq!(
            daylight["update"]["changes"][0]["key"],
            "palette.primary.500"
        );
        assert_eq!(daylight["update"]["changes"][0]["after"], "#112233");
        assert!(daylight["update"]["kept"].as_array().unwrap().is_empty());
        let nord = snapshot["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "nord")
            .unwrap();
        assert!(nord["update"].is_null());
        // And it is still there after a restart.
        let reopened =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), next_shipped())
                .unwrap();
        assert!(reopened.update_for("daylight").is_some());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn what_the_user_changed_is_kept_and_accept_moves_the_rest_and_the_reference() {
        let root = root("update-accept");
        drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
        let mut library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), next_shipped())
                .unwrap();
        // The user changed one of the two keys the update touches, and one it leaves alone.
        let mut mine = library.profile("daylight").unwrap().values.clone();
        mine.insert("palette.primary.500".to_owned(), "#abcdef".to_owned());
        mine.insert("palette.primary.700".to_owned(), "#fedcba".to_owned());
        let edited = library
            .prepare_update("daylight", None, None, None, mine, false)
            .unwrap();
        save_profile(&mut library, edited);
        let update = library.update_for("daylight").unwrap();
        assert_eq!(update.diff.changes.len(), 1);
        assert_eq!(update.diff.changes[0].key, "palette.primary.600");
        assert_eq!(
            (
                update.diff.kept[0].key.as_str(),
                update.diff.kept[0].yours.as_deref(),
                update.diff.kept[0].proposed.as_deref()
            ),
            ("palette.primary.500", Some("#abcdef"), Some("#112233"))
        );

        let answer = library
            .prepare_theme_update("daylight", UpdateAnswer::Update, &[], false)
            .unwrap();
        let accepted = answer.document.expect("the core prepares the document");
        library.write_profile(&accepted).unwrap();
        library.write_reference(&answer.reference).unwrap();
        library
            .write_before(&answer.before.expect("a before file"))
            .unwrap();
        library.publish_profile(accepted);
        library.publish_reference(answer.reference);
        let values = &library.profile("daylight").unwrap().values;
        assert_eq!(values["palette.primary.500"], "#abcdef", "yours, kept");
        assert_eq!(values["palette.primary.600"], "#445566", "accepted");
        assert_eq!(values["palette.primary.700"], "#fedcba", "never touched");
        assert_eq!(library.profile("daylight").unwrap().version, "1.1.0");
        assert!(library.update_for("daylight").is_none());
        assert_eq!(
            reference_file(&root, "daylight").unwrap().version,
            "1.1.0",
            "the reference moved with the document"
        );
        let reopened =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), next_shipped())
                .unwrap();
        assert!(reopened.update_for("daylight").is_none());
        assert_eq!(reopened.profile("daylight").unwrap().values, *values);
        // Nothing waits any more: a second accept is refused.
        assert!(
            library
                .prepare_theme_update("daylight", UpdateAnswer::Update, &[], false)
                .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }

    fn apply_answer(library: &mut ThemeLibrary, answer: PreparedUpdateAnswer) {
        if let Some(document) = answer.document {
            library.write_profile(&document).unwrap();
            library.publish_profile(document);
        }
        library.write_reference(&answer.reference).unwrap();
        library.publish_reference(answer.reference);
        if let Some(before) = answer.before {
            library.write_before(&before).unwrap();
        }
    }

    fn entry(library: &ThemeLibrary, id: &str) -> Value {
        library.snapshot(&BTreeMap::new(), "")["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == id)
            .cloned()
            .unwrap()
    }

    #[test]
    fn an_update_lists_what_is_mine_and_go_back_returns_to_the_state_before() {
        let root = root("update-before-and-back");
        drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
        let mut library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), next_shipped())
                .unwrap();
        let mut mine = library.profile("daylight").unwrap().values.clone();
        mine.insert("palette.primary.500".to_owned(), "#abcdef".to_owned());
        mine.insert("palette.primary.700".to_owned(), "#fedcba".to_owned());
        let edited = library
            .prepare_update("daylight", None, None, None, mine, false)
            .unwrap();
        save_profile(&mut library, edited);
        let document_before = fs::read_to_string(profile_path(&root, "daylight")).unwrap();
        let reference_before = fs::read_to_string(reference_path(&root, "daylight")).unwrap();

        // The snapshot says what is the user's, and offers nothing to go back to yet.
        let waiting = entry(&library, "daylight");
        assert_eq!(
            waiting["update"]["mine"],
            json!([{ "key": "palette.primary.700", "value": "#fedcba" }])
        );
        assert!(waiting["before"].is_null());

        // A key that is no conflict cannot be settled with gloof's value.
        for refused in ["palette.primary.600", "palette.nothing"] {
            assert!(
                library
                    .prepare_theme_update(
                        "daylight",
                        UpdateAnswer::Update,
                        &[refused.to_owned()],
                        false
                    )
                    .is_err(),
                "{refused}"
            );
        }
        assert!(
            library
                .prepare_theme_update("daylight", UpdateAnswer::Back, &[], false)
                .is_err(),
            "nothing to go back to"
        );

        let answer = library
            .prepare_theme_update(
                "daylight",
                UpdateAnswer::Update,
                &["palette.primary.500".to_owned()],
                false,
            )
            .unwrap();
        apply_answer(&mut library, answer);
        let values = &library.profile("daylight").unwrap().values;
        assert_eq!(values["palette.primary.500"], "#112233", "gloof's, chosen");
        assert_eq!(values["palette.primary.600"], "#445566");
        assert_eq!(values["palette.primary.700"], "#fedcba", "mine, untouched");
        assert!(library.update_for("daylight").is_none());
        let updated = entry(&library, "daylight");
        assert!(updated["update"].is_null());
        assert_eq!(updated["version"], "1.1.0");
        let before = &updated["before"];
        assert_eq!(
            (before["from"].as_str(), before["to"].as_str()),
            (Some("1.0.0"), Some("1.1.0"))
        );
        assert_eq!(before["date"].as_str().map(str::len), Some(10));
        assert_eq!(before["values"]["palette.primary.500"], "#abcdef");

        // Go back: the document and the reference return, the file goes, the update waits again.
        let answer = library
            .prepare_theme_update("daylight", UpdateAnswer::Back, &[], false)
            .unwrap();
        apply_answer(&mut library, answer);
        let before_file = before_path(&root, "daylight");
        // `apply_answer` wrote nothing for a removal but the removal itself.
        assert!(!before_file.exists());
        assert_eq!(
            fs::read_to_string(profile_path(&root, "daylight")).unwrap(),
            document_before
        );
        assert_eq!(
            fs::read_to_string(reference_path(&root, "daylight")).unwrap(),
            reference_before
        );
        assert_eq!(library.profile("daylight").unwrap().version, "1.0.0");
        assert!(library.update_for("daylight").is_some());
        assert!(entry(&library, "daylight")["before"].is_null());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_before_file_that_cannot_be_read_offers_no_way_back_and_is_never_fatal() {
        let root = root("update-before-unreadable");
        drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
        let mut library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), next_shipped())
                .unwrap();
        let answer = library
            .prepare_theme_update("daylight", UpdateAnswer::Update, &[], false)
            .unwrap();
        apply_answer(&mut library, answer);
        fs::write(before_path(&root, "daylight"), "date = [broken").unwrap();
        assert!(entry(&library, "daylight")["before"].is_null());
        assert!(
            library
                .prepare_theme_update("daylight", UpdateAnswer::Back, &[], false)
                .is_err()
        );
        // The next update replaces it.
        let mut later = next_shipped();
        for document in &mut later {
            if document.id == "daylight" {
                document.version = "1.2.0".to_owned();
                document
                    .values
                    .insert("palette.primary.600".to_owned(), "#778899".to_owned());
            }
        }
        let mut library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), later).unwrap();
        let answer = library
            .prepare_theme_update("daylight", UpdateAnswer::Update, &[], false)
            .unwrap();
        apply_answer(&mut library, answer);
        let before = entry(&library, "daylight")["before"].clone();
        assert_eq!(before["from"], "1.1.0");
        assert_eq!(before["to"], "1.2.0");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn keep_mine_moves_the_reference_alone_and_the_version_is_not_offered_again() {
        let root = root("update-keep");
        drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
        let mut library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), next_shipped())
                .unwrap();
        let before = fs::read_to_string(profile_path(&root, "daylight")).unwrap();
        let reference = library.prepare_reference("daylight").unwrap().unwrap();
        library.write_reference(&reference).unwrap();
        library.publish_reference(reference);
        assert_eq!(
            fs::read_to_string(profile_path(&root, "daylight")).unwrap(),
            before,
            "no setting changed"
        );
        assert!(library.update_for("daylight").is_none());
        let reopened =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), next_shipped())
                .unwrap();
        assert!(reopened.update_for("daylight").is_none());
        // The next version is offered again.
        let mut later = next_shipped();
        for document in &mut later {
            if document.id == "daylight" {
                document.version = "1.2.0".to_owned();
                document
                    .values
                    .insert("palette.primary.600".to_owned(), "#778899".to_owned());
            }
        }
        let later =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), later).unwrap();
        let update = later.update_for("daylight").unwrap();
        assert_eq!(
            (update.from.as_str(), update.to.as_str()),
            ("1.1.0", "1.2.0")
        );
        // What the user kept out of 1.1.0 is theirs: gloof touching it again is listed as kept.
        assert!(update.diff.changes.is_empty());
        assert_eq!(update.diff.kept.len(), 1);
        assert_eq!(
            update.diff.kept[0].yours.as_deref(),
            Some(daylight_value("palette.primary.600").as_str())
        );
        assert_eq!(update.diff.kept[0].proposed.as_deref(), Some("#778899"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_value_an_earlier_gloof_shipped_is_gloofs_not_the_users() {
        let profile = |pairs: &[(&str, &str)]| ThemeProfile {
            values: pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
            ..shipped_documents().remove(0)
        };
        let former = BTreeMap::from([
            ("a".to_owned(), vec!["1".to_owned()]),
            ("b".to_owned(), vec!["2".to_owned()]),
        ]);
        let reference = profile(&[("a", "9"), ("b", "9"), ("c", "9")]);
        // `a` holds a former value, `b` a value of the user's own, `c` no former value at all.
        let stored = profile(&[("a", "1"), ("b", "5"), ("c", "1")]);
        let adjusted = adjust_with_former(&former, &reference, &stored).expect("adjusted");
        assert_eq!(
            adjusted.values,
            profile(&[("a", "1"), ("b", "9"), ("c", "9")]).values
        );
        // Nothing former in the document: the reference stays as it is.
        assert!(adjust_with_former(&former, &reference, &reference).is_none());
    }

    #[test]
    fn a_document_left_on_former_values_is_offered_the_current_ones_once() {
        let (key, former) = former_shipped_values()
            .get("daylight")
            .and_then(|keys| keys.iter().next())
            .map(|(key, values)| (key.clone(), values[0].clone()))
            .expect("Daylight has former values");
        let root = root("former-values");
        let mut library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert!(root.join(REFERENCE_DIR).join(FORMER_VALUES_MARKER).exists());
        // A library from before the references: the document kept what an earlier gloof shipped.
        let stale = library
            .prepare_update(
                "daylight",
                None,
                None,
                None,
                BTreeMap::from([(key.clone(), former.clone())]),
                false,
            )
            .unwrap();
        save_profile(&mut library, stale);
        drop(library);
        let current = daylight_value(&key);
        assert!(
            ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new())
                .unwrap()
                .update_for("daylight")
                .is_none(),
            "the pass ran at the first start: nothing changes once it is done"
        );
        fs::remove_file(root.join(REFERENCE_DIR).join(FORMER_VALUES_MARKER)).unwrap();
        let mut library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        let update = library.update_for("daylight").expect("an update waits");
        assert!(update.diff.kept.is_empty());
        assert_eq!(
            update.diff.changes,
            vec![crate::theme_updates::Change {
                key: key.clone(),
                before: Some(former.clone()),
                after: Some(current),
            }]
        );
        // `Keep mine` holds: the pass does not run again.
        let reference = library.prepare_reference("daylight").unwrap().unwrap();
        library.write_reference(&reference).unwrap();
        library.publish_reference(reference);
        drop(library);
        let reopened = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert!(reopened.update_for("daylight").is_none());
        assert_eq!(
            reopened.themes["daylight"].profile.values.get(&key),
            Some(&former),
            "the user's document keeps its value"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restore_original_moves_the_reference_too_and_a_removed_theme_has_no_update() {
        let root = root("update-restore-removed");
        drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
        let mut library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), next_shipped())
                .unwrap();
        assert!(library.update_for("daylight").is_some());
        // Restoring puts the shipped document back, version 1.1.0 values included.
        let restored = library.prepare_restore("daylight").unwrap();
        let reference = library.prepare_reference("daylight").unwrap().unwrap();
        library.write_profile(&restored).unwrap();
        library.write_reference(&reference).unwrap();
        library.publish_profile(restored);
        library.publish_reference(reference);
        assert!(library.update_for("daylight").is_none());
        assert_eq!(
            library.profile("daylight").unwrap().values["palette.primary.500"],
            "#112233"
        );
        // A removed Theme has no update; it comes back as gloof ships it, with its reference.
        library.delete_profile("compact-dock").unwrap();
        assert!(library.update_for("compact-dock").is_none());
        drop(library);
        let mut library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), next_shipped())
                .unwrap();
        assert!(!library.contains("compact-dock"));
        assert!(library.update_for("compact-dock").is_none());
        assert_eq!(
            library.bring_back(ThemeProfileKind::Layer).unwrap(),
            ["compact-dock"]
        );
        assert!(library.update_for("compact-dock").is_none());
        assert_eq!(
            library.profile("compact-dock").unwrap().values["dock.items.gap"],
            "10px"
        );
        assert_eq!(
            reference_file(&root, "compact-dock").unwrap().version,
            "1.1.0"
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Rosé Pine and Tokyo Night are no longer shipped: a new library does not have them, and a user
    /// who has one keeps it as it is, active or not, with no update and nothing to restore.
    #[test]
    fn a_theme_gloof_no_longer_ships_stays_as_the_user_has_it() {
        let root = root("no-longer-shipped");
        let mut earlier = shipped_documents();
        for (id, name) in [("rose-pine", "Rosé Pine"), ("tokyo-night", "Tokyo Night")] {
            assert!(earlier.iter().all(|document| document.id != id), "{id}");
            let mut document = earlier
                .iter()
                .find(|document| document.id == "nord")
                .unwrap()
                .clone();
            document.id = id.to_owned();
            document.name = name.to_owned();
            earlier.push(document);
        }
        let mut library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), earlier).unwrap();
        let edited = library
            .prepare_update(
                "rose-pine",
                None,
                None,
                None,
                BTreeMap::from([("palette.primary.500".to_owned(), "#abcdef".to_owned())]),
                false,
            )
            .unwrap();
        save_profile(&mut library, edited);
        let activation = library.prepare_activation("rose-pine").unwrap();
        library.write_activation(&activation).unwrap();
        library.publish_activation(activation);
        drop(library);
        let files =
            || ["rose-pine", "tokyo-night"].map(|id| fs::read(profile_path(&root, id)).unwrap());
        let before = files();

        // The second opening is a later start of the same version.
        for _ in 0..2 {
            let library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
            assert_eq!(library.active_id(), "rose-pine");
            assert_eq!(files(), before);
            for id in ["rose-pine", "tokyo-night"] {
                assert!(library.contains(id), "{id}");
                assert!(library.update_for(id).is_none(), "{id}");
                assert!(library.prepare_restore(id).is_err(), "{id}");
            }
            assert!(library.updates_waiting().is_empty());
        }

        // Once deleted, it is gone: gloof has nothing to bring back.
        let mut library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        library.delete_profile("tokyo-night").unwrap();
        assert!(library.shipped_removed().is_empty());
        drop(library);
        let library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert!(!library.contains("tokyo-night"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_theme_a_new_version_adds_is_installed_with_its_reference() {
        let root = root("update-new-theme");
        let mut with_extra = shipped_documents();
        let mut extra = with_extra
            .iter()
            .find(|doc| doc.id == "nord")
            .unwrap()
            .clone();
        extra.id = "fjord".to_owned();
        extra.name = "Fjord".to_owned();
        with_extra.push(extra.clone());
        drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
        let library =
            ThemeLibrary::open_or_seed_shipping(root.clone(), BTreeMap::new(), with_extra).unwrap();
        assert!(library.contains("fjord"));
        assert!(library.update_for("fjord").is_none());
        assert_eq!(reference_file(&root, "fjord"), Some(extra));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removing_what_ships_is_remembered_and_bring_them_back_reinstalls_it() {
        let root = root("bring-back");
        let mut library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert!(library.shipped_removed().is_empty());
        library.delete_profile("nord").unwrap();
        library.delete_profile("daylight").unwrap();
        library.delete_profile("wide-dock").unwrap();
        let snapshot = library.snapshot(&BTreeMap::new(), "sha256:active");
        assert_eq!(
            snapshot["shipped_removed"],
            json!({
                "themes": [
                    { "id": "daylight", "name": "Daylight" },
                    { "id": "nord", "name": "Nord" }
                ],
                "layers": [ { "id": "wide-dock", "name": "Wide dock" } ]
            })
        );
        // Only the Themes come back; the layer stays removed.
        let ids = library.bring_back(ThemeProfileKind::Base).unwrap();
        assert_eq!(ids, ["daylight", "nord"]);
        assert!(library.contains("nord") && library.contains("daylight"));
        assert!(!library.contains("wide-dock"));
        assert_eq!(
            library.profile("nord").unwrap(),
            library.bundled_original("nord").unwrap(),
            "as gloof ships it"
        );
        assert_eq!(library.shipped_removed().len(), 1);
        assert!(
            fs::read_to_string(root.join(STATE_FILE))
                .unwrap()
                .contains("wide-dock")
        );
        assert!(
            !fs::read_to_string(root.join(STATE_FILE))
                .unwrap()
                .contains("nord")
        );
        assert!(library.bring_back(ThemeProfileKind::Base).is_err());
        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#000000")).unwrap();
        assert!(reopened.contains("nord") && !reopened.contains("wide-dock"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_shipped_layer_removed_by_a_save_is_remembered_with_the_composition() {
        let root = root("layer-removal");
        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let removal = library.prepare_layer_removal("wide-dock").unwrap();
        assert!(removal.is_shipped());
        let dismissed = BTreeSet::from(["wide-dock".to_owned()]);
        let prepared = library
            .prepare_composition("my-theme", &[], &LayerTargets::new(), &dismissed)
            .unwrap()
            .expect("remembering a removal is a write of the library");
        assert!(prepared.updated_body.contains("wide-dock"));
        // A layer of one's own is not remembered, and a Theme that is no layer is not removed here.
        assert!(library.prepare_layer_removal("my-theme").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deletion_protects_active_and_base_themes_and_remembers_removed_presets() {
        let root = root("deletion");
        let mut library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert!(
            library
                .delete_profile("my-theme")
                .unwrap_err()
                .contains("active")
        );
        assert!(
            library
                .delete_profile(BASE_THEME_ID)
                .unwrap_err()
                .contains("cannot be deleted")
        );

        let nord_body = fs::read_to_string(profile_path(&root, "nord")).unwrap();
        library.delete_profile("nord").unwrap();
        assert!(!library.contains("nord"));
        assert!(!profile_path(&root, "nord").exists());
        assert!(
            fs::read_to_string(root.join(STATE_FILE))
                .unwrap()
                .contains("nord")
        );
        // The state tombstone remains authoritative after an interrupted deletion.
        fs::write(profile_path(&root, "nord"), nord_body).unwrap();
        let reopened = ThemeLibrary::open_or_seed(root.clone(), values("#000000")).unwrap();
        assert!(!reopened.contains("nord"));
        assert!(!profile_path(&root, "nord").exists());
        assert!(reopened.contains(BASE_THEME_ID));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prepares_updates_duplicates_and_activation_without_publishing_early() {
        let root = root("transactions");
        let mut library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let current_revision = library.revision("my-theme").unwrap().to_owned();
        let update = library
            .prepare_update(
                "my-theme",
                Some(&current_revision),
                Some("Aurora"),
                Some("Aurora over the desktop."),
                values("#123456"),
                true,
            )
            .unwrap();
        library.write_profile(&update).unwrap();
        assert_eq!(
            library.profile("my-theme").unwrap().values[id_of("--primary-500")],
            "#112233"
        );
        library.publish_profile(update);
        assert_eq!(library.profile("my-theme").unwrap().name, "Aurora");
        assert_eq!(
            library.profile("my-theme").unwrap().description.as_deref(),
            Some("Aurora over the desktop.")
        );

        let duplicate = library
            .prepare_duplicate("my-theme", values("#123456"), "My theme copy", None)
            .unwrap();
        let duplicate_id = duplicate.id.clone();
        library.write_profile(&duplicate).unwrap();
        library.publish_profile(duplicate);
        assert_eq!(duplicate_id, "my-theme-copy");
        assert_eq!(
            library
                .profile(&duplicate_id)
                .unwrap()
                .description
                .as_deref(),
            Some("Aurora over the desktop.")
        );

        let activation = library.prepare_activation(&duplicate_id).unwrap();
        library.write_activation(&activation).unwrap();
        assert_eq!(library.active_id(), "my-theme");
        library.publish_activation(activation);
        assert_eq!(library.active_id(), duplicate_id);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sparse_layers_compose_in_activation_order_without_flattening_the_base() {
        let root = root("layers");
        // "3px" (not material.border.width's real default, "1px") — a value
        // matching the real registry default would be stripped by `strip_redundant_keys` on seed,
        // defeating this test's whole premise (my-theme carrying its own explicit override).
        let mut current = values("#112233");
        current.insert(
            id_of("--dock-frame-border-top-width").to_owned(),
            "3px".to_owned(),
        );
        let mut library = ThemeLibrary::open_or_seed(root.clone(), current.clone()).unwrap();

        for (id, width) in [("dock-frame", "6px"), ("bold-frame", "9px")] {
            let profile = ThemeProfile {
                format: FORMAT_VERSION,
                id: id.to_owned(),
                name: id.replace('-', " "),
                version: "1.0.0".to_owned(),
                kind: ThemeProfileKind::Layer,
                author: None,
                description: Some("Dock-only sparse layer".to_owned()),
                provenance: None,
                values: BTreeMap::from([(
                    id_of("--dock-frame-border-top-width").to_owned(),
                    width.to_owned(),
                )]),
            };
            let prepared = library
                .prepare_import(profile.clone(), profile.values)
                .unwrap();
            library.write_profile(&prepared).unwrap();
            library.publish_profile(prepared);
            let activation = library.prepare_layer_toggle(id, true).unwrap();
            library.write_activation(&activation).unwrap();
            library.publish_activation(activation);
        }

        assert_eq!(library.active_layer_ids(), ["dock-frame", "bold-frame"]);
        assert_eq!(
            library.active_composed_values().unwrap()[id_of("--dock-frame-border-top-width")],
            "9px"
        );
        assert_eq!(
            library.resolved_profile_values("my-theme").unwrap()
                [id_of("--dock-frame-border-top-width")],
            "3px"
        );
        let mut manually_edited = library.active_composed_values().unwrap();
        manually_edited.insert(
            id_of("--dock-frame-border-top-width").to_owned(),
            "12px".to_owned(),
        );
        let captured = library.values_for_active_capture(&manually_edited).unwrap();
        assert_eq!(
            captured["bold-frame"][id_of("--dock-frame-border-top-width")],
            "12px"
        );
        assert_eq!(
            captured["my-theme"][id_of("--dock-frame-border-top-width")],
            "3px"
        );
        assert!(
            library
                .delete_profile("bold-frame")
                .unwrap_err()
                .contains("active")
        );

        let disable = library.prepare_layer_toggle("bold-frame", false).unwrap();
        library.write_activation(&disable).unwrap();
        library.publish_activation(disable);
        assert_eq!(
            library.active_composed_values().unwrap()[id_of("--dock-frame-border-top-width")],
            "6px"
        );
        let snapshot =
            library.snapshot(&library.active_composed_values().unwrap(), "sha256:active");
        assert_eq!(snapshot["active_layers"][0], "dock-frame");
        let layer = snapshot["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == "dock-frame")
            .unwrap();
        assert_eq!(layer["kind"], "layer");
        assert_eq!(layer["active"], true);
        assert_eq!(layer["values"].as_object().unwrap().len(), 1);

        // The ordered origin stack (base Theme, then each active
        // layer) settings.js feeds `originOf`/`cascadeOf` — base first with its own sparse
        // document (here just the one genuine override this test seeded), then "dock-frame" with
        // its own single key, in activation order; "bold-frame" is absent since it was disabled
        // above.
        let stack = snapshot["stack"].as_array().unwrap();
        assert_eq!(stack.len(), 2);
        assert_eq!(stack[0]["kind"], "base");
        assert_eq!(stack[0]["id"], "my-theme");
        assert_eq!(stack[0]["name"], "My theme");
        assert_eq!(
            stack[0]["values"][id_of("--dock-frame-border-top-width")],
            "3px"
        );
        assert_eq!(stack[1]["kind"], "layer");
        assert_eq!(stack[1]["id"], "dock-frame");
        assert_eq!(stack[1]["name"], "dock frame");
        assert_eq!(
            stack[1]["values"][id_of("--dock-frame-border-top-width")],
            "6px"
        );

        let reopened = ThemeLibrary::open_or_seed(root.clone(), current).unwrap();
        assert_eq!(reopened.active_layer_ids(), ["dock-frame"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_focus_offsets_convert_from_box_edge_to_center_distance() {
        assert_eq!(focus_center_offset_from_legacy("-6px", "4px"), "4px");
        assert_eq!(focus_center_offset_from_legacy("-6px", "3px"), "4.5px");
        assert_eq!(focus_center_offset_from_legacy("-9px", "10px"), "4px");
        assert_eq!(focus_center_offset_from_legacy("0px", "4px"), "-2px");
        assert_eq!(
            focus_center_offset_from_legacy("var(--legacy-focus)", "var(--focus-height)"),
            "calc(-1 * (var(--legacy-focus)) - .5 * (var(--focus-height)))"
        );
    }

    /// A `library.toml` written by a build that still ran the legacy-CSS migration carries
    /// `legacy_css_migrated`: it must keep loading, and the key is not written back.
    #[test]
    fn the_retired_legacy_css_migrated_key_is_read_and_dropped() {
        let root = root("legacy-css-migrated-key");
        drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
        let state_path = root.join(STATE_FILE);
        let state = fs::read_to_string(&state_path).unwrap();
        assert!(!state.contains("legacy_css_migrated"), "{state}");
        fs::write(&state_path, format!("{state}legacy_css_migrated = true\n")).unwrap();

        let mut library = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        let activation = library.prepare_activation("nord").unwrap();
        library.write_activation(&activation).unwrap();
        library.publish_activation(activation);
        assert_eq!(library.active_id(), "nord");
        let rewritten = fs::read_to_string(&state_path).unwrap();
        assert!(!rewritten.contains("legacy_css_migrated"), "{rewritten}");
        fs::remove_dir_all(root).unwrap();
    }

    fn new_layer(library: &mut ThemeLibrary, name: &str, key: &str, value: &str) -> String {
        let prepared = library
            .prepare_new_layer(
                name,
                BTreeMap::from([(key.to_owned(), value.to_owned())]),
                None,
                &[],
            )
            .unwrap();
        let id = prepared.id().to_owned();
        library.write_profile(&prepared).unwrap();
        library.publish_profile(prepared);
        id
    }

    fn targets_of(entries: &[(&str, &[&str])]) -> LayerTargets {
        entries
            .iter()
            .map(|(id, list)| {
                (
                    (*id).to_owned(),
                    list.iter().map(|target| (*target).to_owned()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn a_layer_reaches_what_its_targets_name_and_everything_without_any() {
        // No entry: everywhere, a surface that has no type (the popups) included.
        assert!(layer_reaches(None, Some("dock"), "dock-right"));
        assert!(layer_reaches(None, None, "flyout"));
        let list = ["dock-right".to_owned(), "type:bar".to_owned()];
        assert!(
            layer_reaches(Some(&list), Some("dock"), "dock-right"),
            "by name"
        );
        assert!(layer_reaches(Some(&list), Some("bar"), "side"), "by type");
        assert!(!layer_reaches(Some(&list), Some("dock"), "dock-left"));
        assert!(
            !layer_reaches(Some(&list), None, "dock-right"),
            "not a popup"
        );
        assert!(is_valid_target("dock-right") && is_valid_target("a_1"));
        assert!(!is_valid_target("") && !is_valid_target("Dock") && !is_valid_target("-x"));
    }

    #[test]
    fn the_targets_of_the_layers_are_kept_with_the_composition_and_an_old_state_reads_as_before() {
        let root = root("targets");
        let mut library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert!(library.layer_targets().is_empty());
        let state_path = root.join(STATE_FILE);
        // A library that never targeted a layer is written without the table: older files and older
        // gloof stay as they were.
        let plain = fs::read_to_string(&state_path).unwrap();
        assert!(!plain.contains("layer_targets"), "{plain}");

        let key = id_of("--dock-frame-border-top-width");
        let right = new_layer(&mut library, "Right", key, "6px");
        let wide = new_layer(&mut library, "Wide", key, "9px");
        let layers = vec![wide.clone(), right.clone()];
        let table = targets_of(&[
            (&right, &["dock-right"]),
            (&wide, &["type:bar", "type:dock"]),
        ]);
        let activation = library
            .prepare_composition("my-theme", &layers, &table, &BTreeSet::new())
            .unwrap()
            .expect("a new composition");
        library.write_activation(&activation).unwrap();
        library.publish_activation(activation);
        assert_eq!(library.layer_targets(), &table);

        // The same composition again writes nothing; a different table alone is a change.
        assert!(
            library
                .prepare_composition("my-theme", &layers, &table, &BTreeSet::new())
                .unwrap()
                .is_none()
        );
        let moved = targets_of(&[
            (&right, &["dock-left"]),
            (&wide, &["type:bar", "type:dock"]),
        ]);
        assert!(
            library
                .prepare_composition("my-theme", &layers, &moved, &BTreeSet::new())
                .unwrap()
                .is_some()
        );

        // On disk, and read back the same.
        let written = fs::read_to_string(&state_path).unwrap();
        assert!(written.contains("[layer_targets]"), "{written}");
        let reopened = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert_eq!(reopened.layer_targets(), &table);
        assert_eq!(reopened.active_layer_ids(), layers);

        // Turning a layer off keeps its entry, and turning it on brings the reach back.
        let off = library.prepare_layer_toggle(&right, false).unwrap();
        library.write_activation(&off).unwrap();
        library.publish_activation(off);
        assert_eq!(library.active_layer_ids(), std::slice::from_ref(&wide));
        assert_eq!(library.layer_targets()[&right], ["dock-right"]);
        let on = library.prepare_layer_toggle(&right, true).unwrap();
        library.write_activation(&on).unwrap();
        library.publish_activation(on);
        assert_eq!(library.active_layer_ids(), [wide.clone(), right.clone()]);

        // A layer that is deleted takes its entry with it.
        let off = library.prepare_layer_toggle(&right, false).unwrap();
        library.write_activation(&off).unwrap();
        library.publish_activation(off);
        library.delete_profile(&right).unwrap();
        assert!(!library.layer_targets().contains_key(&right));
        let after = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert!(!after.layer_targets().contains_key(&right));

        // A state written before the table existed reads with every layer everywhere; a stale or
        // empty entry never makes a library unreadable.
        let state = fs::read_to_string(&state_path).unwrap();
        let base = state.split("[layer_targets]").next().unwrap().to_owned();
        fs::write(
            &state_path,
            format!("{base}[layer_targets]\ngone-layer = [\"dock\"]\n{wide} = []\nmy-theme = [\"bar\"]\n"),
        )
        .unwrap();
        let tolerant = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert!(
            tolerant.layer_targets().is_empty(),
            "{:?}",
            tolerant.layer_targets()
        );
        assert_eq!(tolerant.active_layer_ids(), std::slice::from_ref(&wide));
        fs::write(&state_path, &base).unwrap();
        let older = ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap();
        assert!(older.layer_targets().is_empty());
        assert_eq!(older.active_layer_ids(), [wide]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_pile_composes_a_theme_per_surface_and_the_global_one_leaves_targeted_layers_out() {
        let root = root("stack");
        let mut library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let key = id_of("--dock-frame-border-top-width");
        let right = new_layer(&mut library, "Right", key, "6px");
        let wide = new_layer(&mut library, "Wide", key, "9px");
        let layers = vec![right.clone(), wide.clone()];
        let table = targets_of(&[(&right, &["dock-right"])]);
        let stack = library
            .style_stack("my-theme", &layers, &table, None)
            .unwrap();
        let theme = |name: &str| {
            stack.theme_for(
                crate::style::Slice::Dock,
                &loof_ipc::SurfaceId::new_public(name).unwrap(),
            )[key]
                .clone()
        };
        // `wide` is global and last: it covers `right` on the Dock it targets.
        assert_eq!(theme("dock-right"), "9px");
        let reversed = library
            .style_stack("my-theme", &[wide.clone(), right.clone()], &table, None)
            .unwrap();
        let surface = loof_ipc::SurfaceId::new_public("dock-right").unwrap();
        assert_eq!(
            reversed.theme_for(crate::style::Slice::Dock, &surface)[key],
            "6px"
        );
        assert_eq!(
            reversed.theme_for(
                crate::style::Slice::Dock,
                &loof_ipc::SurfaceId::new_public("dock-left").unwrap()
            )[key],
            "9px"
        );
        assert_eq!(reversed.global()[key], "9px", "without the targeted layer");
        // The previewed document of a layer stands in its place.
        let draft = BTreeMap::from([(key.to_owned(), "1px".to_owned())]);
        let edited = library
            .style_stack(
                "my-theme",
                &[wide, right.clone()],
                &table,
                Some((&right, &draft)),
            )
            .unwrap();
        assert_eq!(
            edited.theme_for(crate::style::Slice::Dock, &surface)[key],
            "1px"
        );
        // A name that is no layer is refused.
        assert!(
            library
                .style_stack("my-theme", &["nobody".to_owned()], &table, None)
                .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_new_layer_takes_a_free_name_and_id_beside_the_library_and_the_pending_ones() {
        let root = root("new-layer");
        let mut library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        let key = id_of("--dock-frame-border-top-width");
        let first = new_layer(&mut library, "Main", key, "6px");
        assert_eq!(first, "main");
        let values = BTreeMap::from([(key.to_owned(), "7px".to_owned())]);
        let second = library
            .prepare_new_layer("main", values.clone(), None, &[])
            .unwrap();
        assert_eq!(second.name(), "main 2", "the name is taken, case apart");
        assert_eq!(second.id(), "main-2");
        // Two layers prepared in one save do not meet.
        let third = library
            .prepare_new_layer("Main", values.clone(), None, &[&second])
            .unwrap();
        assert_eq!((third.name(), third.id()), ("Main 3", "main-3"));
        // A layer is found by where it came from, and removed with its document.
        let provenance = ThemeProvenance {
            source: "migration".to_owned(),
            item: Some("look:x:main".to_owned()),
        };
        let made = library
            .prepare_new_layer("Marked", values, Some(provenance), &[])
            .unwrap();
        let made_id = made.id().to_owned();
        library.write_profile(&made).unwrap();
        library.publish_profile(made);
        assert_eq!(
            library.layer_from("migration", "look:x:main").unwrap().id,
            made_id
        );
        assert!(library.layer_from("migration", "look:y:main").is_none());
        let removal = library.prepare_layer_removal(&made_id).unwrap();
        library.write_removal(&removal).unwrap();
        assert!(!root.join(format!("{made_id}.toml")).exists());
        library.rollback_removal(&removal).unwrap();
        assert!(root.join(format!("{made_id}.toml")).exists(), "put back");
        library.write_removal(&removal).unwrap();
        library.publish_removal(removal);
        assert!(!library.contains(&made_id));
        // A base Theme is not removable this way.
        assert!(library.prepare_layer_removal("my-theme").is_err());
        assert!(library.prepare_layer_removal("nobody").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn revisions_and_ids_are_closed() {
        let root = root("guards");
        let library = ThemeLibrary::open_or_seed(root.clone(), values("#112233")).unwrap();
        assert!(
            library
                .prepare_update(
                    "my-theme",
                    Some("stale"),
                    None,
                    None,
                    values("#123456"),
                    true,
                )
                .unwrap_err()
                .starts_with("conflict:")
        );
        assert!(validate_id("../escape").is_err());
        assert!(validate_name("").is_err());
        assert!(validate_description(&"x".repeat(241)).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    /// Each Theme and layer gloof ships has the stamp of its current values, and no stamp
    /// names one it no longer ships: a Theme changed without its stamp would show the release of
    /// its former values.
    #[test]
    fn every_shipped_theme_has_the_stamp_of_its_values() {
        let stamps: ShippedStamps =
            serde_json::from_str(SHIPPED_THEME_STAMPS).expect("the stamps read");
        let documents = shipped_documents();
        let mut stale = Vec::new();
        for document in &documents {
            let fingerprint = content_fingerprint(&document.values);
            match stamps.get(&document.id) {
                None => stale.push(format!("`{}` has no stamp", document.id)),
                Some(stamp) if stamp.fingerprint != fingerprint => stale.push(format!(
                    "`{}` changed: {fingerprint}, the stamp says {}",
                    document.id, stamp.fingerprint
                )),
                Some(_) => {}
            }
        }
        for id in stamps.keys() {
            if !documents.iter().any(|document| document.id == *id) {
                stale.push(format!("`{id}` has a stamp and is no longer shipped"));
            }
        }
        assert!(
            stale.is_empty(),
            "The stamps of the shipped Themes are stale: {}.\nRun `python scripts/shipped-theme-stamps.py` \
             from the root of the repository and commit crates/loof-core/assets/shipped-theme-stamps.json \
             with the change. If the script then writes the same fingerprints, it reads \
             crates/loof-core/src/themes.rs otherwise than the core: fix the script.",
            stale.join("; ")
        );
    }

    #[test]
    fn the_release_of_a_shipped_theme_is_the_one_of_its_current_values_only() {
        let values: BTreeMap<String, String> =
            [("dock.items.gap".to_owned(), "8px".to_owned())].into();
        let stamps: ShippedStamps = [
            (
                "compact-dock".to_owned(),
                ShippedStamp {
                    fingerprint: content_fingerprint(&values),
                    gloof: Some("0.1.0-beta.11".to_owned()),
                },
            ),
            (
                "wide-dock".to_owned(),
                ShippedStamp {
                    fingerprint: content_fingerprint(&values),
                    gloof: None,
                },
            ),
        ]
        .into();
        assert_eq!(
            shipped_in_with(&stamps, "compact-dock", &values).as_deref(),
            Some("0.1.0-beta.11")
        );
        // Older values, a stamp that waits for its release, a Theme without a stamp: no release.
        let older: BTreeMap<String, String> =
            [("dock.items.gap".to_owned(), "20px".to_owned())].into();
        assert_eq!(shipped_in_with(&stamps, "compact-dock", &older), None);
        assert_eq!(shipped_in_with(&stamps, "wide-dock", &values), None);
        assert_eq!(shipped_in_with(&stamps, "nord", &values), None);
        // The fingerprint is the one the script computes: sorted `key<TAB>value<LF>` lines.
        let two: BTreeMap<String, String> = [
            ("b".to_owned(), "2".to_owned()),
            ("a".to_owned(), "1".to_owned()),
        ]
        .into();
        assert_eq!(
            content_fingerprint(&two),
            format!(
                "sha256:{}",
                loof_update::lower_hex(&Sha256::digest(b"a\t1\nb\t2\n"))
            )
        );
    }

    /// A `before` file of an earlier build has no `shipped_in`: it still reads, without one.
    #[test]
    fn a_before_file_of_an_earlier_build_still_reads() {
        let file: BeforeFile = toml::from_str(
            "date = \"2026-11-20\"\nfrom = \"1.0.0\"\nto = \"1.0.0\"\ndocument = \"\"\nreference = \"\"\n",
        )
        .expect("an earlier before file reads");
        assert_eq!(file.shipped_in, None);
        assert!(!toml::to_string(&file).unwrap().contains("shipped_in"));
    }
}
