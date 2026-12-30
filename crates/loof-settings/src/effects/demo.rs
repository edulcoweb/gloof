use std::sync::Mutex;
use std::time::Duration;

use loof_settings_model::effects::ParamSpec;
use serde_json::{Value, json};

const ORGANIC_MOTION: &str = super::organic_motion::EFFECT;
const SYSTRAY: &str = "gloof-systray-organic-drag";
const WAVE: &str = "wave-pack";
const APP_RESPONSE: &str = super::app_response::EFFECT;
const SURFACE_MOTION: &str = super::popup_motion::EFFECT;
const LIQUID: &str = super::liquid::EFFECT;
const WEATHER: &str = super::weather::EFFECT;

/// The color picker that the scenario opens (common value): `ghost_background` of the Systray
/// Effect for `effect-color-picker`, `color` of Dock app response for `effect-unpin-picker`. The
/// capture shows the popover.
static PICKER_OPEN: Mutex<Option<(&str, &str)>> = Mutex::new(None);

/// The picker of this setting opens at its creation (demonstration captures only).
pub(super) fn picker_open(effect: &str, name: &str, surface: Option<&str>) -> bool {
    surface.is_none()
        && PICKER_OPEN
            .lock()
            .is_ok_and(|open| *open == Some((effect, name)))
}

/// The cards of Dock app response and of Popup motion that the scenario freezes: the parameter, the value of the card, the
/// time into its demonstration (ms) and whether the pointer is on it.
static FROZEN: Mutex<Vec<(String, String, u32, bool)>> = Mutex::new(Vec::new());

/// The card of `name` (a choice of Dock app response) that the scenario freezes, as its index among the
/// values of `spec`, the time into its demonstration and whether it is shown hovered.
pub(crate) fn frozen(
    effect: &str,
    name: &str,
    spec: &ParamSpec,
) -> Option<(usize, Duration, bool)> {
    if effect != APP_RESPONSE && effect != SURFACE_MOTION && effect != LIQUID {
        return None;
    }
    let list = FROZEN.lock().ok()?;
    let (_, value, ms, hover) = list.iter().find(|entry| entry.0 == name)?;
    // `rest`: no card plays, every card of the grid is at rest.
    let index = if value == "rest" {
        usize::MAX
    } else {
        spec.choices
            .iter()
            .position(|choice| choice.value == *value)?
    };
    Some((index, Duration::from_millis(u64::from(*ms)), *hover))
}

/// The time into its demonstration at which the scenario freezes the card of `effect` that it
/// names `name` (`wind=gust@2600`), whatever its value: the cards of Weather's Wind, Rain and
/// Lightning.
pub(crate) fn frozen_card(effect: &str, name: &str) -> Option<Duration> {
    if effect != WEATHER {
        return None;
    }
    let list = FROZEN.lock().ok()?;
    let (_, _, ms, _) = list.iter().find(|entry| entry.0 == name)?;
    Some(Duration::from_millis(u64::from(*ms)))
}

/// Freezes the cards of a scenario of Carve (`carve-effect-play:…`): the text is the one of
/// [`parse_frozen`].
pub(crate) fn freeze(cards: &str) {
    if let Ok(mut frozen) = FROZEN.lock() {
        *frozen = parse_frozen(cards);
    }
}

/// `launch=ripple@700,focus=press@325!` → the cards to freeze (`!` after the time: hovered);
/// `launch=rest@0` leaves every card of that grid at rest.
fn parse_frozen(text: &str) -> Vec<(String, String, u32, bool)> {
    text.split(',')
        .filter_map(|part| {
            let (name, rest) = part.split_once('=')?;
            let (value, time) = rest.split_once('@')?;
            let hover = time.ends_with('!');
            let ms = time.trim_end_matches('!').parse().ok()?;
            Some((name.to_owned(), value.to_owned(), ms, hover))
        })
        .collect()
}

/// The demonstration `effects` snapshot: `available`, `revision`, `effects`, `assignments`,
/// `surfaces`. The magnification is saved, enabled on all Docks.
pub fn snapshot() -> Value {
    let mut snapshot = json!({
        "available": true,
        "revision": "offline-demo-effects",
        "effects": [
            {
                "id": APP_RESPONSE, "name": "Dock app response", "version": "1.5.0", "author": "gloof",
                "description": "Animates how Dock icons answer their app: launch, focus, close, unpin, attention and the focus indicator.",
                "targets": ["dock"], "zones": ["dock.icon.launch", "dock.icon.focus", "dock.icon.close", "dock.icon.unpin", "dock.icon.attention", "dock.focus.follow"],
                "parameters": {
                    "launch": { "kind": "choice", "default": "bounce",
                                "values": ["bounce", "pulse", "rise", "ripple", "orbit", "none"],
                                "labels": { "bounce": "Bounce", "pulse": "Pulse", "rise": "Rise & settle", "ripple": "Ripple", "orbit": "Orbit", "none": "None" } },
                    "focus": { "kind": "choice", "default": "press",
                               "values": ["press", "pulse", "light-up", "lift", "ripple", "none"],
                               "labels": { "press": "Press", "pulse": "Pulse", "light-up": "Light up", "lift": "Lift", "ripple": "Ripple", "none": "None" } },
                    "close": { "kind": "choice", "default": "deflate",
                               "values": ["deflate", "fade", "shrink-to-dot", "sink", "dissolve", "none"],
                               "labels": { "deflate": "Deflate", "fade": "Fade", "shrink-to-dot": "Shrink to dot", "sink": "Sink", "dissolve": "Dissolve", "none": "None" } },
                    "unpin": { "kind": "choice", "default": "poof",
                               "values": ["fade", "poof", "burn", "zap", "pop", "swirl", "shatter", "none"],
                               "labels": { "fade": "Fade", "poof": "Poof", "burn": "Burn", "zap": "Zap", "pop": "Pop", "swirl": "Swirl", "shatter": "Shatter", "none": "None" } },
                    "ungroup": { "kind": "choice", "default": "dislock",
                                 "values": ["dislock", "burst", "fade", "zap", "none"],
                                 "labels": { "dislock": "Dislock", "burst": "Burst", "fade": "Fade", "zap": "Zap", "none": "None" } },
                    "attention": { "kind": "choice", "default": "glow",
                                   "values": ["glow", "pulse", "bounce", "ring", "wiggle", "breathe", "dot", "none"],
                                   "labels": { "glow": "Glow", "pulse": "Pulse", "bounce": "Bounce", "ring": "Ring", "wiggle": "Wiggle", "breathe": "Breathe", "dot": "Badge dot", "none": "None" } },
                    "intensity": { "kind": "number", "default": 1.0, "min": 0.5, "max": 2.0, "step": 0.05 },
                    "color": { "kind": "color", "default": "var(--primary-300, #c887d3)" },
                    "duration": { "kind": "number", "default": 600.0, "min": 300.0, "max": 1500.0, "step": 10.0 },
                    "timeout": { "kind": "number", "default": 10.0, "min": 2.0, "max": 30.0, "step": 1.0 },
                    "particles": { "kind": "number", "default": 7.0, "min": 3.0, "max": 14.0, "step": 1.0 },
                    "spread": { "kind": "length", "default": "30px", "min": 8.0, "max": 96.0, "step": 1.0 },
                    "attention-color": { "kind": "color", "default": "var(--primary-200, #dab9df)" },
                    "attention-period": { "kind": "number", "default": 1100.0, "min": 200.0, "max": 5000.0, "step": 50.0 },
                    "attention-glow": { "kind": "length", "default": "13px", "min": 2.0, "max": 32.0, "step": 1.0 }
                },
                "protected": true, "deletable": false
            },
            {
                "id": SURFACE_MOTION, "name": "Popup motion", "version": "3.0.0", "author": "gloof",
                "description": "Animates how Flyouts, Panels and Overlays open and close.",
                "targets": ["surfaces"], "zones": ["surfaces.motion.enter", "surfaces.motion.exit"],
                "parameters": super::popup_motion::demo_parameters(),
                "protected": true, "deletable": false
            },
            {
                "id": LIQUID, "name": "Liquid", "version": "1.0.0", "author": "gloof",
                "description": "Docks, Bars and popups turn liquid: they ripple when you sweep, click, or open and close them.",
                "targets": ["bar", "dock", "surfaces"],
                "zones": ["bar.body", "dock.icon.float", "surfaces.body"],
                "parameters": {
                    "character": { "kind": "choice", "default": "water",
                                   "values": ["water", "honey", "mercury"],
                                   "labels": { "water": "Water", "honey": "Honey", "mercury": "Mercury" } },
                    "amount": { "kind": "number", "default": 1.0, "min": 0.0, "max": 8.0, "step": 0.05 },
                    "stiffness": { "kind": "number", "default": 280.0, "min": 20.0, "max": 6000.0, "step": 10.0 },
                    "wave_speed": { "kind": "number", "default": 380.0, "min": 50.0, "max": 1200.0, "step": 10.0 },
                    "damping": { "kind": "number", "default": 7.0, "min": 1.0, "max": 60.0, "step": 1.0 },
                    "viscosity": { "kind": "number", "default": 300.0, "min": 0.0, "max": 3000.0, "step": 25.0 },
                    "highlights": { "kind": "number", "default": 0.4, "min": 0.0, "max": 1.0, "step": 0.01 }
                },
                "protected": true, "deletable": false
            },
            {
                "id": WEATHER, "name": "Weather", "version": "1.0.0", "author": "gloof",
                "description": "One sky over Docks, Bars and popups: a wind that leans the icons and stirs the glass, rain that slides down it, and lightning that strikes across the desktop.",
                "targets": ["bar", "dock", "surfaces"],
                "zones": ["bar.wind", "dock.wind", "surfaces.wind", "bar.rain", "dock.rain", "surfaces.rain", "bar.lightning", "dock.lightning", "surfaces.lightning"],
                "parameters": {
                    "wind": { "kind": "boolean", "default": true },
                    "wind_intensity": { "kind": "number", "default": 50.0, "min": 0.0, "max": 100.0, "step": 1.0 },
                    "wind_frequency": { "kind": "number", "default": 50.0, "min": 0.0, "max": 100.0, "step": 1.0 },
                    "wind_variability": { "kind": "number", "default": 50.0, "min": 0.0, "max": 100.0, "step": 1.0 },
                    "rain": { "kind": "boolean", "default": false },
                    "rain_intensity": { "kind": "number", "default": 50.0, "min": 0.0, "max": 100.0, "step": 1.0 },
                    "rain_size": { "kind": "number", "default": 50.0, "min": 0.0, "max": 100.0, "step": 1.0 },
                    "rain_speed": { "kind": "number", "default": 50.0, "min": 0.0, "max": 100.0, "step": 1.0 },
                    "rain_impact": { "kind": "number", "default": 30.0, "min": 0.0, "max": 100.0, "step": 1.0 },
                    "lightning": { "kind": "boolean", "default": false },
                    "lightning_flash": { "kind": "number", "default": 50.0, "min": 0.0, "max": 100.0, "step": 1.0 },
                    "lightning_bolt": { "kind": "number", "default": 50.0, "min": 0.0, "max": 100.0, "step": 1.0 },
                    "lightning_frequency": { "kind": "number", "default": 50.0, "min": 0.0, "max": 100.0, "step": 1.0 },
                    "lightning_tint": { "kind": "number", "default": 0.0, "min": 0.0, "max": 100.0, "step": 1.0 },
                    "lightning_color": { "kind": "color", "default": "var(--primary-500, #b853ca)" }
                },
                "protected": true, "deletable": false
            },
            {
                "id": SYSTRAY, "name": "Bar systray drag motion", "version": "1.2.0", "author": "gloof",
                "description": "Reordering the Bar's systray: a moving slot, a guided drop flight and a landing bounce.",
                "targets": ["bar"], "zones": ["module.systray.drag"],
                "related_modules": ["systray"], "module_hooks": ["systray.drag"],
                "parameters": {
                    "pickup_scale": { "kind": "number", "default": 1.22, "min": 1.0, "max": 1.6, "step": 0.01 },
                    "ghost_background": { "kind": "color", "default": "var(--chip, rgba(255,255,255,.055))" },
                    "ghost_radius": { "kind": "radius", "default": "6px", "min": 0.0, "max": 20.0, "step": 1.0 },
                    "landing_glow_color": { "kind": "color", "default": "var(--primary-motion, #c887d3)" },
                    "lift_duration_ms": { "kind": "number", "default": 140.0, "min": 0.0, "max": 600.0, "step": 10.0 }
                },
                "protected": true, "deletable": false
            },
            {
                "id": WAVE, "name": "Wave pack", "version": "0.3.1", "author": "Someone Else",
                "description": "An imported Dock wave that also owns the icon transform.",
                "targets": ["dock"], "zones": ["dock.icon.transform"],
                "parameters": {
                    "amplitude": { "kind": "number", "default": 1.5, "min": 1.0, "max": 2.0, "step": 0.1 }
                },
                "protected": false, "deletable": true
            }
        ],
        "assignments": [
            { "effect": ORGANIC_MOTION, "enabled": true, "scope": { "kind": "all_docks" },
              "parameters": { "magnification_scale": 2.5 } },
            { "effect": LIQUID, "enabled": true, "scope": { "kind": "all_docks" } },
            { "effect": SURFACE_MOTION, "enabled": true,
              "scope": { "kind": "presentations", "kinds": ["flyout", "panel", "overlay"] } }
        ],
        "surfaces": [
            { "id": "top", "kind": "bar" },
            { "id": "main-dock", "kind": "dock" },
            { "id": "side-dock", "kind": "dock" }
        ]
    });
    // The situation Focus follow of Dock app response, the first Effect: a `json!` this size cannot
    // hold them all.
    if let Some(parameters) = snapshot["effects"][0]["parameters"].as_object_mut()
        && let Some(follow) = follow_parameters().as_object()
    {
        parameters.extend(follow.clone());
    }
    // Dock organic motion, after Popup motion where Dock magnification stood.
    if let Some(effects) = snapshot["effects"].as_array_mut() {
        effects.insert(2, organic_motion());
    }
    snapshot
}

/// Dock organic motion: the wave and the drag of the icons, two choices and their settings,
/// the ones of the two Effects it was.
fn organic_motion() -> Value {
    json!({
        "id": ORGANIC_MOTION, "name": "Dock organic motion", "version": "1.0.0", "author": "gloof",
        "description": "Dock icons swell in a wave under the pointer and move with weight and spring when dragged, systray included.",
        "targets": ["dock"], "zones": ["dock.icon.transform", "dock.icon.drag"],
        "parameters": {
            "magnification": { "kind": "choice", "default": "wave",
                               "values": ["wave", "none"],
                               "labels": { "wave": "Wave", "none": "None" } },
            "magnification_scale": { "kind": "number", "default": 2.0, "min": 1.0, "max": 3.0, "step": 0.05 },
            "influence": { "kind": "length", "default": "100px", "min": 20.0, "max": 240.0, "step": 5.0 },
            "drag": { "kind": "choice", "default": "organic",
                      "values": ["organic", "none"],
                      "labels": { "organic": "Organic", "none": "None" } },
            "pickup_scale": { "kind": "number", "default": 2.0, "min": 1.0, "max": 3.0, "step": 0.05 },
            "rise": { "kind": "length", "default": "12px", "min": 0.0, "max": 40.0, "step": 1.0 },
            "spring": { "kind": "number", "default": 0.18, "min": 0.05, "max": 0.5, "step": 0.01 },
            "momentum": { "kind": "number", "default": 0.8, "min": 0.3, "max": 0.95, "step": 0.01 },
            "tilt": { "kind": "number", "default": 0.7, "min": 0.0, "max": 2.0, "step": 0.05 },
            "tilt_limit": { "kind": "number", "default": 20.0, "min": 0.0, "max": 45.0, "step": 1.0 },
            "relax_duration_ms": { "kind": "number", "default": 160.0, "min": 0.0, "max": 500.0, "step": 10.0 },
            "neighbor_pop_duration_ms": { "kind": "number", "default": 340.0, "min": 0.0, "max": 800.0, "step": 10.0 },
            "group_dwell_ms": { "kind": "number", "default": 350.0, "min": 100.0, "max": 1500.0, "step": 10.0 },
            "group_container_scale": { "kind": "number", "default": 1.15, "min": 1.0, "max": 1.6, "step": 0.05 },
            "group_duration_ms": { "kind": "number", "default": 260.0, "min": 0.0, "max": 800.0, "step": 10.0 }
        },
        "protected": true, "deletable": false
    })
}

/// The choice Focus follow of Dock app response and the seven settings of its glide.
fn follow_parameters() -> Value {
    json!({
        "follow": { "kind": "choice", "default": "slide",
                    "values": ["slide", "none"],
                    "labels": { "slide": "Slide", "none": "None" } },
        "follow_duration_ms": { "kind": "number", "default": 350.0, "min": 80.0, "max": 1200.0, "step": 10.0 },
        "follow_hide_open_indicator_at_percent": { "kind": "number", "default": 86.0, "min": 0.0, "max": 100.0, "step": 1.0 },
        "follow_stretch_force": { "kind": "number", "default": 0.025, "min": 0.0, "max": 0.06, "step": 0.001 },
        "follow_stretch_limit": { "kind": "number", "default": 5.5, "min": 1.0, "max": 8.0, "step": 0.1 },
        "follow_inertia": { "kind": "number", "default": 0.62, "min": 0.1, "max": 0.78, "step": 0.01 },
        "follow_arrival_impact": { "kind": "number", "default": 0.0035, "min": 0.0, "max": 0.01, "step": 0.0005 },
        "follow_minimum_arrival_scale": { "kind": "number", "default": 0.4, "min": 0.1, "max": 1.0, "step": 0.05 }
    })
}
