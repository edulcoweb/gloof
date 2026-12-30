//! Library demonstration data and states, for the captures without a core
//! (`LOOF_SETTINGS_GPUI_OFFLINE=1` and `LOOF_SETTINGS_GPUI_SHELL_DEMO=library…`). Never active
//! without these variables: the real core does not go through here.
//!
//! The shipped Themes carry the values of their presets (`crates/loof-core/src/themes.rs`), reduced
//! to the tokens the preview reads: their thumbnails and strokes are those of the real product.

use gpui::{Context, Window};
use loof_settings_model::catalog::{item_route, tab_route};
use loof_settings_model::route::LibraryTab;
use serde_json::{Value, json};

use crate::app::Shell;
use crate::client::Snapshot;

/// The width of the Library panel of Carve, in the captures.
const PANEL_DEMO_WIDTH: f32 = 400.;

/// The demo is a Library or a Composition one (not the keyboard sweep, which keeps the base
/// composition).
fn library_demo() -> bool {
    std::env::var("LOOF_SETTINGS_GPUI_SHELL_DEMO")
        .is_ok_and(|name| name.starts_with("library") || name.starts_with("composition"))
}

/// The preview tokens of gloof's shipped presets (`loof-core/src/themes.rs`).
fn preset(id: &str) -> Value {
    match id {
        "gloof" => json!({
            "material.blur": "16px", "material.opacity": "0.98", "material.shadow-opacity": "0.6",
            "material.border.width": "0px", "shape.radius-lg": "26px",
            "surfaces.flyout.frame.radius": "{shape.radius}",
            "dock.items.gap": "20px", "dock.frame.padding.top": "6px",
            "dock.frame.padding.left": "16px", "dock.frame.padding.right": "16px",
            "dock.modules.applications.indicators.focus.width": "24px",
            "dock.modules.applications.indicators.focus.height": "5px",
            "dock.modules.applications.indicators.focus.radius": "4px" }),
        "daylight" => json!({
            "palette.plane.bg": "#f4f1ec", "palette.plane.surface": "#fbfaf7",
            "palette.plane.raised": "#ffffff", "palette.plane.overlay": "#ece8e1",
            "palette.border.default": "#cfc8bd", "palette.primary.500": "#e78b84",
            "palette.text.default": "#fffffff0", "palette.text.muted": "#ffffffc4",
            "palette.text.strong": "#ffffff", "shape.radius": "10px", "shape.radius-sm": "6px",
            "shape.radius-lg": "22px", "material.opacity": "0.04",
            "material.grain.opacity": "0.12", "material.border.opacity": "0.23",
            "material.shadow-opacity": "0.12",
            "shell.background.material": "thin", "bar.composed.text": "#ffffff",
            "dock.background.color": "color-mix(in srgb, {palette.plane.bg} 59%, transparent)",
            "dock.frame.margin.bottom": "4px", "dock.frame.padding.top": "6px",
            "dock.frame.padding.left": "8px", "dock.frame.padding.right": "8px",
            "dock.frame.border.color": "color-mix(in srgb, {palette.plane.raised} calc({material.border.opacity} * 100%), transparent)",
            "dock.items.icon-size": "35px", "dock.items.gap": "6px",
            "dock.modules.applications.indicators.open-window.color": "{palette.primary.500}",
            "dock.modules.applications.indicators.focus.width": "20px",
            "dock.modules.applications.indicators.focus.height": "5px",
            "dock.modules.applications.indicators.focus.radius": "{shape.radius-sm}",
            "dock.frame.radius.top-left": "{shape.radius-lg}", "dock.frame.radius.top-right": "{shape.radius-lg}", "dock.frame.radius.bottom-right": "{shape.radius-lg}", "dock.frame.radius.bottom-left": "{shape.radius-lg}" }),
        "nord" => json!({
            "palette.plane.bg": "#2e3440", "palette.plane.surface": "#343b49",
            "palette.plane.raised": "#3b4252", "palette.plane.overlay": "#434c5e",
            "palette.border.default": "#616e88", "palette.primary.500": "#5e81ac",
            "palette.text.default": "#d8dee9", "palette.text.muted": "#aab3c5",
            "palette.text.strong": "#eceff4", "shape.radius-lg": "16px", "shape.radius-sm": "4px",
            "material.blur": "16px", "material.opacity": "1", "material.shadow-opacity": "0.6",
            "bar.background.color": "{palette.plane.bg}", "modules.common.chip.enabled": "1",
            "modules.common.chip.background.color": "{palette.border.default}",
            "dock.background.color": "{palette.plane.overlay}", "dock.frame.radius.top-left": "{shape.radius}", "dock.frame.radius.top-right": "{shape.radius}", "dock.frame.radius.bottom-right": "{shape.radius}", "dock.frame.radius.bottom-left": "{shape.radius}",
            "dock.frame.padding.top": "6px", "dock.frame.padding.left": "40px",
            "dock.items.icon-size": "28px", "dock.modules.applications.icons.saturation": "60",
            "dock.modules.applications.icons.brightness": "120",
            "dock.modules.applications.indicators.focus.width": "18px",
            "dock.modules.applications.indicators.focus.radius": "2px",
            "surfaces.flyout.frame.radius": "{shape.radius}" }),
        "catppuccin-mocha" => json!({
            "palette.plane.bg": "#11111b", "palette.plane.surface": "#181825",
            "palette.plane.raised": "#1e1e2e", "palette.plane.overlay": "#313244",
            "palette.border.default": "#585b70", "palette.primary.500": "#585b70",
            "palette.text.default": "#bac2de", "palette.text.muted": "#9399b2",
            "palette.text.strong": "#cdd6f4", "shape.radius-lg": "8px", "shape.radius-sm": "4px",
            "material.opacity": "0.35", "material.shadow-opacity": "0.3",
            "shell.background.material": "blur",
            "shell.background.color": "color-mix(in srgb, {palette.plane.surface} 30%, transparent)",
            "modules.common.chip.enabled": "1", "modules.common.chip.background.color": "#313244",
            "dock.frame.padding.top": "8px",
            "dock.modules.applications.indicators.focus.width": "20px",
            "dock.modules.applications.indicators.focus.height": "2px",
            "surfaces.flyout.background.color":
                "color-mix(in srgb, {palette.plane.surface} 47%, transparent)" }),
        "everforest-bundled" => json!({
            "palette.plane.bg": "#232a2e", "palette.plane.surface": "#2d353b",
            "palette.plane.raised": "#343f44", "palette.plane.overlay": "#3d484d",
            "palette.border.default": "{palette.primary.700}", "palette.primary.500": "#a7c080",
            "palette.primary.700": "#5d7146",
            "palette.text.default": "#d3c6aa", "palette.text.muted": "#859289",
            "palette.text.strong": "#e6dfc7", "shape.radius": "10px",
            "material.blur": "10px", "material.border.width": "2px", "material.opacity": "0.5",
            "material.shadow-opacity": "0.5",
            "shell.background.color": "color-mix(in srgb, {palette.border.default} 10%, transparent)",
            "shell.background.material": "blur",
            "dock.frame.border.color": "color-mix(in srgb, {palette.border.default} 15%, transparent)",
            "dock.frame.radius.top-left": "{shape.radius}", "dock.frame.radius.top-right": "{shape.radius}", "dock.frame.radius.bottom-right": "{shape.radius}", "dock.frame.radius.bottom-left": "{shape.radius}",
            "dock.items.gap": "20px", "dock.items.icon-size": "30px",
            "dock.frame.padding.top": "10px", "dock.frame.padding.left": "20px",
            "dock.modules.applications.icons.saturation": "41",
            "dock.modules.applications.indicators.focus.width": "8px",
            "dock.modules.applications.indicators.focus.height": "5px",
            "dock.modules.applications.indicators.focus.radius": "4px" }),
        "windows-11-dark" => json!({
            "palette.plane.bg": "#171717", "palette.plane.surface": "#202020",
            "palette.plane.raised": "#272727", "palette.plane.overlay": "#2d2d2d",
            "palette.border.default": "#525252", "palette.primary.500": "#60cdff",
            "palette.text.default": "#d6d6d6", "palette.text.muted": "#a6a6a6",
            "palette.text.strong": "#ffffff",
            "palette.primary.200": "#b3e5ff",
            "bar.background.color": "#60cdff00", "bar.background.material": "off",
            "shell.background.material": "blur",
            "shell.background.color": "color-mix(in srgb, {palette.primary.200} 5%, transparent)",
            "dock.background.blur-radius": "48px",
            "dock.frame.border.color": "{palette.border.default}",
            "dock.frame.radius.top-left": "{shape.radius-sm}", "dock.frame.radius.top-right": "{shape.radius-sm}", "dock.frame.radius.bottom-right": "{shape.radius-sm}", "dock.frame.radius.bottom-left": "{shape.radius-sm}", "dock.frame.padding.top": "6px",
            "dock.items.icon-size": "36px",
            "dock.modules.applications.indicators.focus.width": "20px",
            "dock.modules.applications.indicators.focus.height": "5px",
            "dock.modules.applications.indicators.focus.radius": "4px" }),
        "dark-11-unglassy" => json!({
            "palette.plane.bg": "#171717", "palette.plane.surface": "#202020",
            "palette.plane.raised": "#272727", "palette.plane.overlay": "#2d2d2d",
            "palette.border.default": "#525252", "palette.primary.500": "#3eabff",
            "palette.text.default": "#d6d6d6", "palette.text.muted": "#a6a6a6",
            "palette.text.strong": "#ffffff", "shape.radius-lg": "16px", "shape.radius-sm": "4px",
            "material.blur": "8px", "material.opacity": "0.9", "material.shadow-opacity": "0.5",
            "shell.background.material": "off",
            "shell.background.color": "color-mix(in srgb, {palette.primary.500} 0%, transparent)",
            "modules.common.chip.enabled": "1", "modules.common.chip.background.color": "{palette.plane.bg}",
            "dock.background.blur-radius": "0px", "dock.frame.border.width.top": "0px", "dock.frame.border.width.right": "0px", "dock.frame.border.width.bottom": "0px", "dock.frame.border.width.left": "0px",
            "dock.frame.radius.top-left": "{shape.radius-sm}", "dock.frame.radius.top-right": "{shape.radius-sm}", "dock.frame.radius.bottom-right": "{shape.radius-sm}", "dock.frame.radius.bottom-left": "{shape.radius-sm}", "dock.items.gap": "8px",
            "dock.items.icon-size": "28px", "dock.frame.padding.top": "6px",
            "dock.modules.applications.indicators.focus.height": "5px",
            "dock.modules.applications.indicators.focus.radius": "4px" }),
        _ => json!({}),
    }
}

/// Adds to the demonstration snapshot enough to fill the Library: Themes and layers with
/// author, version and original preset, Effects, installed Modules and their usage.
///
/// Reserved for the Library demonstrations (`LOOF_SETTINGS_GPUI_SHELL_DEMO=library…`) and for the
/// keyboard run sheet: the other demonstrations without a core keep the base snapshot (composition
/// without a layer, no Effects). Only the Library demonstrations make Gloof the fallback Theme and
/// enable "My Gloof" with two layers: the keyboard run sheet keeps the base composition.
pub fn enrich(snapshot: &mut Snapshot) {
    // The keyboard run sheet (`keyboard`) sweeps the Library: it needs enough to fill it.
    let wanted =
        library_demo() || std::env::var_os("LOOF_SETTINGS_GPUI_KEYBOARD_SELFTEST").is_some();
    if !wanted {
        return;
    }
    let bundled = |id: &str, name: &str, author: &str, version: &str, values: &str| {
        json!({ "id": id, "name": name, "kind": "base", "revision": format!("demo-{id}"),
            "version": version, "author": author, "deletable": true,
            "provenance": { "source": "bundled" }, "values": preset(values),
            "original": { "name": name, "values": preset(values) } })
    };
    let themes = snapshot.appearance["library"]["themes"].as_array_mut();
    if let Some(themes) = themes {
        themes.extend([
            json!({ "id": "everforest", "name": "Everforest Night", "kind": "base", "revision": "demo-ef",
                "version": "2.1.0", "author": "Mira K.", "deletable": true,
                "provenance": { "source": "import" },
                "values": { "palette.primary.500": "#a7c080", "palette.plane.bg": "#2d353b",
                            "palette.plane.surface": "#343f44", "palette.plane.raised": "#3d484d",
                            "palette.plane.overlay": "#475258", "palette.border.default": "#5c6a72",
                            "palette.text.default": "#d3c6aa", "shape.radius": "6px",
                            "material.opacity": "0.9" } }),
            json!({ "id": "rose-dusk", "name": "Rosé Dusk", "kind": "base", "revision": "demo-rd",
                "version": "1.3.0", "author": "Tomás V.", "deletable": true,
                "provenance": { "source": "import" },
                "values": { "palette.primary.500": "#c4a7e7", "palette.plane.bg": "#232136",
                            "palette.plane.surface": "#2a273f", "palette.plane.raised": "#393552",
                            "palette.plane.overlay": "#44415a", "palette.text.default": "#e0def4",
                            "shape.radius": "12px", "shape.radius-lg": "20px",
                            "material.opacity": "0.85" } }),
            bundled("daylight", "Daylight", "gloof", "1.0.0", "daylight"),
            bundled("nord", "Nord", "Nord / gloof adaptation", "1.2.0", "nord"),
            bundled(
                "catppuccin-mocha",
                "Catppuccin Mocha",
                "Catppuccin / gloof adaptation",
                "1.0.0",
                "catppuccin-mocha",
            ),
            bundled(
                "everforest-bundled",
                "Everforest",
                "sainnhe / gloof adaptation",
                "1.0.0",
                "everforest-bundled",
            ),
            bundled("windows-11-dark", "Dark 11", "gloof", "1.0.0", "windows-11-dark"),
            bundled(
                "dark-11-unglassy",
                "Dark 11 Unglassy",
                "gloof",
                "1.0.0",
                "dark-11-unglassy",
            ),
            // The shipped layers (core) and that of the `mods/dock-primary-frame` package, with
            // their real values; "Calm motion" is an imported layer.
            json!({ "id": "compact-dock", "name": "Compact dock", "kind": "layer", "revision": "demo-cd",
                "version": "1.0.0", "author": "gloof", "deletable": true,
                "provenance": { "source": "bundled", "item": "gloof" },
                "description": "A tighter Dock: smaller icons, narrower gaps and a slimmer frame.",
                "values": { "dock.items.icon-size": "28px", "dock.items.gap": "8px",
                            "dock.frame.padding.top": "2px", "dock.frame.padding.bottom": "2px",
                            "dock.frame.padding.left": "8px", "dock.frame.padding.right": "8px" } }),
            json!({ "id": "frosted-dock", "name": "Frosted dock", "kind": "layer", "revision": "demo-fd",
                "version": "1.0.0", "author": "gloof", "deletable": true,
                "provenance": { "source": "bundled", "item": "gloof" },
                "description": "A frosted-glass Dock: strong blur and a light fill.",
                "values": { "dock.background.blur-radius": "48px",
                            "dock.background.grain.opacity": "0.14",
                            "dock.background.color":
                                "color-mix(in srgb, {palette.plane.surface} 35%, transparent)",
                            "dock.frame.border.color":
                                "color-mix(in srgb, {palette.primary.500} 45%, transparent)" } }),
            json!({ "id": "dock-primary-frame-layer", "name": "Dock primary frame", "kind": "layer",
                "revision": "demo-pf", "version": "2.0.0", "author": "gloof", "deletable": true,
                "description": "A focused Theme layer that gives every Dock a wide primary frame.",
                "values": { "dock.background.color":
                                "color-mix(in srgb, {palette.plane.surface} 8%, transparent)",
                            "dock.frame.border.width.top": "6px", "dock.frame.border.width.right": "6px", "dock.frame.border.width.bottom": "6px", "dock.frame.border.width.left": "6px",
                            "dock.frame.border.color": "{palette.primary.500}",
                            "dock.frame.radius.top-left": "28px", "dock.frame.radius.top-right": "28px", "dock.frame.radius.bottom-right": "28px", "dock.frame.radius.bottom-left": "28px",
                            "dock.background.blur-radius": "0px" } }),
            json!({ "id": "calm-motion", "name": "Calm motion", "kind": "layer",
                "revision": "demo-cm", "version": "0.4.0", "author": "you", "deletable": true,
                "provenance": { "source": "import" },
                "values": { "dock.motion.spring": "0.3", "bar.background.grain.opacity": "0.9",
                            "shell.background.color": "#0b3d3a" } }),
        ]);
        // A Theme the demonstration already holds (`LOOF_SETTINGS_GPUI_OFFLINE_THEME`) is listed once,
        // as the shipped preset it is (author, version, provenance).
        let mut seen = std::collections::BTreeSet::new();
        themes.reverse();
        themes.retain(|theme| seen.insert(theme["id"].to_string()));
        themes.reverse();
        for theme in themes.iter_mut() {
            if theme["id"] == "wide-dock" {
                theme["version"] = json!("2.0.0");
                theme["author"] = json!("gloof");
                theme["provenance"] = json!({ "source": "bundled", "item": "gloof" });
                theme["values"] = json!({ "dock.frame.extent": "fill" });
            }
        }
        if library_demo() {
            // The product's library: Gloof is the factory Theme (never deleted), "My Gloof" its double,
            // active with two layers.
            for theme in themes.iter_mut() {
                if theme["id"] == "gloof" {
                    theme["undeletable"] = json!(true);
                    theme["deletable"] = json!(false);
                    theme["version"] = json!("1.0.0");
                    theme["author"] = json!("gloof");
                    theme["provenance"] = json!({ "source": "bundled" });
                    theme["values"] = preset("gloof");
                }
            }
            let mut mine = preset("gloof");
            mine["modules.common.chip.enabled"] = json!("1");
            mine["modules.common.chip.background.color"] = json!("{palette.border.default}");
            mine["dock.items.icon-size"] = json!("32px");
            themes.insert(
                0,
                json!({ "id": "my-gloof", "name": "My Gloof", "kind": "base", "revision": "demo-mine",
                    "version": "1.0.0", "deletable": true,
                    "provenance": { "source": "duplicate", "item": "gloof" }, "values": mine }),
            );
        }
    }
    if library_demo() {
        let library = &mut snapshot.appearance["library"];
        library["active_theme"] = json!("my-gloof");
        library["active_layers"] = json!(["wide-dock", "dock-primary-frame-layer"]);
        library["stack"] = json!([{ "kind": "base", "id": "my-gloof", "name": "My Gloof",
            "values": {} }]);
    } else {
        snapshot.appearance["library"]["active_layers"] = json!(["wide-dock"]);
    }
    snapshot.effects = json!({
        "available": true,
        "revision": "demo-effects",
        "effects": [
            { "id": "gloof-dock-organic-motion", "name": "Dock organic motion", "version": "1.0.0",
              "author": "gloof", "targets": ["dock"], "zones": ["items"], "protected": true,
              "deletable": false, "description": "Magnifies the Dock icons under the pointer and gives them weight when you drag them.",
              "parameters": { "scale": {}, "radius": {} } },
            { "id": "gloof-dock-app-response", "name": "Dock app response", "version": "1.4.0",
              "author": "gloof", "targets": ["dock"], "zones": ["items"], "protected": true,
              "deletable": false, "description": "Answers what happens to an app on the Dock, and tells when it needs attention." },
            { "id": "gloof-surface-motion", "name": "Popup motion", "version": "3.0.0",
              "author": "gloof", "targets": ["surfaces"],
              "zones": ["surfaces.motion.enter", "surfaces.motion.exit"], "protected": true,
              "deletable": false,
              "description": "Animates how Flyouts, Panels and Overlays open and close.",
              "parameters": crate::effects::popup_motion::demo_parameters() },
            { "id": "gloof-liquid", "name": "Liquid", "version": "1.0.0", "author": "gloof",
              "targets": ["dock", "bar", "surfaces"], "zones": ["items"], "protected": true,
              "deletable": false,
              "description": "Makes the Docks, the Bars and the popups liquid: they ripple and ring." },
            { "id": "aura", "name": "Aura", "version": "0.3.0", "author": "Mira K.",
              "targets": ["bar", "dock"], "zones": ["frame"], "protected": false, "deletable": true,
              "related_modules": ["tides"] }
        ],
        "assignments": [
            { "effect": "gloof-dock-organic-motion", "enabled": true, "scope": { "kind": "all_docks" } },
            { "effect": "gloof-surface-motion", "enabled": true,
              "scope": { "kind": "presentations", "kinds": ["flyout", "panel", "overlay"] } },
            { "effect": "aura", "enabled": true, "scope": { "kind": "all_bars" } }
        ],
        "surfaces": [
            { "id": "top", "kind": "bar" },
            { "id": "main-dock", "kind": "dock" },
            { "id": "side-dock", "kind": "dock" }
        ],
        // A package the core set aside: it closes Library › Effects.
        "invalid_effects": [
            { "id": "old-trail", "deletable": true,
              "reason": "legacy CSS Effects are no longer supported; this package needs format 3 `[values]`" }
        ]
    });
    snapshot.modules = json!({
        "available": true,
        "revision": "demo-modules",
        "modules": [
            { "id": "tides", "name": "Tides", "version": "2.0.0", "author": "Mira K.",
              "description": "Tide times for a harbour you choose.", "surfaces": ["bar"], "topics": ["net"],
              "options": { "unit": {}, "harbour": {}, "compact": {} }, "deletable": true },
            { "id": "system-health-compact", "name": "System health compact", "version": "1.2.0",
              "author": "gloof lab",
              "description": "CPU, memory and network activity in one compact Bar module.",
              "surfaces": ["bar"], "topics": ["cpu", "ram", "net"],
              "options": { "show-network": {}, "network-mode": {}, "warning-threshold": {} },
              "deletable": true }
        ]
    });
    // The Setups of the library (`appearance.setups`).
    snapshot.appearance["setups"] = demo_setup_entries();
    // The usage: the `top` bar places two Modules.
    let top = &mut snapshot.config["surface"][0];
    top["start"] = json!(["datetime"]);
    top["end"] = json!([{ "type": "tides" }, "cpu"]);
}

/// The Setups of the demonstrations: the manifests the core would read, two of the user's and two
/// that gloof ships. Their Themes are the demonstration library's.
fn demo_manifests() -> Vec<(Value, bool)> {
    vec![
        (
            json!({
                "format": 1, "id": "night-harbor", "name": "Night Harbor", "author": "Mira K.",
                "version": "1.2.0",
                "description": "A dark, quiet desktop: a Bar on top, a Dock below and one on the side screen.",
                "remix_of": { "id": "harbor", "name": "Harbor", "author": "Joe" },
                "requires": { "config": 12 },
                "theme": { "base": { "id": "everforest" }, "layers": [{ "id": "compact-dock" }] },
                "effects": [{ "id": "aura", "enabled": true, "scope": { "kind": "all_bars" } }],
                "desktop": { "surfaces": [
                    { "type": "bar", "name": "top", "screen": "main", "edge": "top",
                      "start": ["datetime"], "center": ["media"], "end": ["cpu", "network", "battery"] },
                    { "type": "dock", "name": "main-dock", "screen": "main", "edge": "bottom",
                      "start": ["applications"], "end": ["trash"] },
                    { "type": "dock", "name": "side-dock", "screen": "side", "edge": "left",
                      "center": ["applications"] },
                ] },
                "screens": [
                    { "id": "main", "role": "primary" },
                    { "id": "side", "role": "ordinal", "index": 1 },
                ],
                "wallpaper": { "title": "Harbor at dusk", "credit": "Photo by Sam",
                               "url": "https://example.com/harbor.jpg" },
            }),
            false,
        ),
        (
            json!({
                "format": 1, "id": "quiet-desk", "name": "Quiet Desk", "version": "1.0.0",
                "description": "Only the look: a soft dusk Theme, your layout untouched.",
                "theme": { "base": { "id": "rose-dusk" } },
            }),
            false,
        ),
        (
            json!({
                "format": 1, "id": "daylight-studio", "name": "Daylight Studio", "version": "1.0.0",
                "description": "Bright and airy, with a floating Dock.",
                "requires": { "config": 12 },
                "theme": { "base": { "id": "daylight" } },
                "desktop": { "surfaces": [
                    { "type": "bar", "name": "top", "screen": "main", "edge": "top",
                      "start": ["datetime"], "end": ["cpu", "network"] },
                    { "type": "dock", "name": "main-dock", "screen": "main", "edge": "bottom",
                      "center": ["applications"] },
                ] },
                "screens": [{ "id": "main", "role": "primary" }],
            }),
            true,
        ),
        (
            json!({
                "format": 1, "id": "nord-compact", "name": "Nord Compact", "version": "1.0.0",
                "description": "Nord, with a slim Dock on the left and a Bar on top.",
                "requires": { "config": 12 },
                "theme": { "base": { "id": "nord" }, "layers": [{ "id": "compact-dock" }] },
                "desktop": { "surfaces": [
                    { "type": "bar", "name": "top", "screen": "main", "edge": "top",
                      "start": ["datetime"], "center": ["media"], "end": ["cpu", "battery"] },
                    { "type": "dock", "name": "main-dock", "screen": "main", "edge": "left",
                      "center": ["applications"] },
                ] },
                "screens": [{ "id": "main", "role": "primary" }],
            }),
            true,
        ),
    ]
}

/// What the core would answer about each Setup of the demonstrations.
fn demo_analysis(manifest: &Value) -> loof_ipc::setup::SetupAnalysis {
    let mut analysis: loof_ipc::setup::SetupAnalysis = serde_json::from_value(json!({
        "manifest": manifest,
        "compatibility": { "current_config_version": 12, "gloof_ok": true },
    }))
    .expect("a demonstration Setup");
    if manifest["id"] == "night-harbor" {
        analysis.dropped = serde_json::from_value(json!([
            { "kind": "third_party_modules", "count": 2, "names": ["weather", "notes"] },
            { "kind": "pinned_items", "count": 1 },
        ]))
        .expect("dropped");
    }
    analysis
}

/// The `appearance.setups` of the demonstration snapshot.
fn demo_setup_entries() -> Value {
    Value::Array(
        demo_manifests()
            .into_iter()
            .map(|(manifest, bundled)| {
                json!({
                    "id": manifest["id"], "name": manifest["name"], "author": manifest["author"],
                    "version": manifest["version"], "description": manifest["description"],
                    "remix_of": manifest["remix_of"], "bundled": bundled, "has_preview": false,
                    "has_desktop": manifest.get("desktop").is_some(),
                    "has_wallpaper": manifest.get("wallpaper").is_some(),
                })
            })
            .collect(),
    )
}

/// What the cards draw: the analyses the core would have given for the Setups of the snapshot. A
/// no-op when the snapshot holds none (the demonstrations other than the Library's).
pub fn adopt_setup_analyses(shell: &mut Shell) {
    for (manifest, _) in demo_manifests() {
        let id = manifest["id"].as_str().unwrap_or_default().to_owned();
        shell
            .settings
            .adopt_setup_analysis(&id, demo_analysis(&manifest));
    }
}

/// The analysis of one demonstration Setup, to try it on.
fn demo_try(id: &str) -> Option<loof_ipc::setup::SetupAnalysis> {
    demo_manifests()
        .into_iter()
        .find(|(manifest, _)| manifest["id"] == id)
        .map(|(manifest, _)| demo_analysis(&manifest))
}

/// Replaces the demo library by `edit` of it (empty states).
fn adopt_library(shell: &mut Shell, cx: &mut Context<Shell>, edit: impl FnOnce(&mut Value)) {
    let mut appearance = crate::offline::demo_snapshot().appearance;
    edit(&mut appearance["library"]);
    let _ = shell.settings.adopt_appearance(&appearance, None);
    shell.changed(cx);
}

/// The demonstration state of a capture: `library` (Themes), `library-sheet` (sheet of a layer),
/// `library-armed` (armed deletion), `library-restore` (sheet of an embedded preset),
/// `library-effects`, `library-effects-surface-motion`, `library-modules` (sheet of an
/// installed Module), `library-setups` (the grid of Setups), `library-setup-sheet` (the sheet of
/// one, Details open), `library-setups-share` and `library-setups-share-embed` (the Share dialog,
/// then with the wallpaper ticked and drafts in progress), `library-setups-try-on` (Carve with the
/// Try on band), `library-setups-trying` (the page of the Setups under that band),
/// `library-grid` and its tabs (the cards),
/// `library-search` (search with no result), then `library-previewing` (Nord enabled and
/// a layer toggled, not yet saved), `library-traits` (search on a trait),
/// `library-in-use` (In use filter: the base and the active layers), `library-layers` (the layers
/// alone, by their "Changes …" row),
/// `library-empty` (nothing of yours, no layer), `library-effects-list` and `library-modules-list`
/// (the rows of the two other libraries), `library-effects-previewing` (an Effect switched on from
/// the Library), then for the v2 sheet:
/// `library-sheet-active` (active base), `library-sheet-inactive` (inactive imported base),
/// `library-sheet-gloof` (the fallback Theme), `library-sheet-module` (placed built-in Module) and
/// `library-sheet-details` (Details open); `library-carve-preview` and `library-carve-preview-effects`
/// (a click on a Theme or an Effect in the panel of Carve). Returns `false` if the name is not a
/// Library one.
pub fn apply(shell: &mut Shell, name: &str, window: &mut Window, cx: &mut Context<Shell>) -> bool {
    use LibraryTab::{Effects, Layers, Modules, Setups, Themes};
    match name {
        "library" => shell.navigate(tab_route(Themes), cx),
        // The Library in Carve's column: the list, a sheet, and `Customize` of a
        // Theme that is not the active one (it becomes the base, then Carve opens on its `Look`).
        "library-carve"
        | "library-carve-sheet"
        | "library-carve-customize"
        | "library-carve-preview"
        | "library-carve-preview-effects" => {
            crate::carve::demo::apply(shell, "carve", window, cx);
            shell.carve_open_library(cx);
            match name {
                "library-carve-sheet" => shell.library_select(Themes, Some("everforest"), cx),
                "library-carve-customize" => shell.library_open_in_theme("everforest", cx),
                // A click on a Theme or an Effect previews it and stays in the panel.
                "library-carve-preview" => {
                    shell.carve_library_preview(Themes, "everforest", cx);
                }
                "library-carve-preview-effects" => {
                    shell.library_open_tab(Effects, cx);
                    shell.carve_library_preview(Effects, "gloof-dock-app-response", cx);
                }
                _ => {}
            }
        }
        // The Library as a 400 px column (the Library panel of Carve), on its list and on a sheet.
        "library-panel" | "library-panel-sheet" => {
            super::view::demo_panel(Some(PANEL_DEMO_WIDTH));
            shell.navigate(
                if name == "library-panel" {
                    tab_route(Themes)
                } else {
                    item_route(Layers, "wide-dock")
                },
                cx,
            );
        }
        "library-sheet" => shell.navigate(item_route(Layers, "wide-dock"), cx),
        "library-armed" => {
            shell.navigate(item_route(Layers, "calm-motion"), cx);
            shell.library.armed = Some((Layers, "calm-motion".to_owned()));
        }
        "library-restore" => shell.navigate(item_route(Themes, "nord"), cx),
        // The sheet v2, one per category and state.
        "library-sheet-active" => shell.navigate(item_route(Themes, "my-gloof"), cx),
        "library-sheet-inactive" => shell.navigate(item_route(Themes, "everforest"), cx),
        "library-sheet-gloof" => shell.navigate(item_route(Themes, "gloof"), cx),
        "library-sheet-module" => shell.navigate(item_route(Modules, "cpu"), cx),
        "library-sheet-details" => {
            shell.navigate(item_route(Themes, "my-gloof"), cx);
            shell.library.details_open = true;
        }
        "library-effects" => shell.navigate(item_route(Effects, "aura"), cx),
        // The sheet of Popup motion, which applies to Flyouts, Panels and Overlays.
        "library-effects-surface-motion" => {
            shell.navigate(item_route(Effects, "gloof-surface-motion"), cx);
        }
        // The sheet of Liquid, its illustration a whole liquid desktop.
        "library-effects-liquid" => shell.navigate(item_route(Effects, "gloof-liquid"), cx),
        "library-modules" => shell.navigate(item_route(Modules, "tides"), cx),
        "library-effects-list" => shell.navigate(tab_route(Effects), cx),
        // An Effect switched on from the Library, not saved yet (Previewing).
        "library-effects-previewing" => {
            shell.navigate(tab_route(Effects), cx);
            shell.edit_effects(cx, |draft| {
                draft.set_effect_enabled("gloof-dock-app-response", true);
            });
        }
        "library-modules-list" => shell.navigate(tab_route(Modules), cx),
        "library-layers-list" => shell.navigate(tab_route(Layers), cx),
        // The grid: each tab, a sheet beside the cards, and the Library panel of Carve (which
        // draws the list, the column being too narrow for two cards).
        "library-grid"
        | "library-grid-layers"
        | "library-grid-effects"
        | "library-grid-modules"
        | "library-grid-setups"
        | "library-grid-sheet"
        | "library-grid-panel" => {
            shell.library.layout = super::grid::LibraryLayout::Grid;
            match name {
                "library-grid-layers" => shell.navigate(tab_route(Layers), cx),
                "library-grid-effects" => shell.navigate(tab_route(Effects), cx),
                "library-grid-modules" => shell.navigate(tab_route(Modules), cx),
                "library-grid-setups" => shell.navigate(tab_route(Setups), cx),
                "library-grid-sheet" => shell.navigate(item_route(Themes, "everforest"), cx),
                "library-grid-panel" => {
                    super::view::demo_panel(Some(PANEL_DEMO_WIDTH));
                    shell.navigate(tab_route(Themes), cx);
                }
                _ => shell.navigate(tab_route(Themes), cx),
            }
        }
        "library-setups" => shell.navigate(tab_route(Setups), cx),
        // The page of the Setups while one is tried on: the band over the grid.
        "library-setups-trying" => {
            shell.navigate(tab_route(Setups), cx);
            if let Some(analysis) = demo_try("night-harbor") {
                shell.library_start_try_on(&analysis, cx);
            }
        }
        "library-setup-sheet" => {
            shell.navigate(item_route(Setups, "night-harbor"), cx);
            shell.library.details_open = true;
        }
        "library-setups-share" | "library-setups-share-embed" => {
            shell.navigate(tab_route(Setups), cx);
            if name.ends_with("embed") {
                // Drafts in progress, which Share leaves out and says so.
                shell.edit_param("dock.defaults.thickness", "72", cx);
                shell.edit_param("palette.primary.500", "#3366ff", cx);
            }
            super::share::demo_dialog(shell, name.ends_with("embed"), cx);
        }
        // Carve, with a Setup on the desktop: the band says who made it, offers its layout, and
        // lists what was left out.
        "library-setups-try-on" => {
            crate::carve::demo::apply(shell, "carve-root", window, cx);
            if let Some(analysis) = demo_try("night-harbor") {
                shell.library_start_try_on(&analysis, cx);
            }
        }
        "library-search" => {
            shell.navigate(tab_route(Themes), cx);
            shell
                .library
                .search
                .update(cx, |input, cx| input.set_value("neon", cx));
        }
        "library-in-use" => {
            shell.navigate(tab_route(Themes), cx);
            shell.library.usage = loof_settings_model::catalog::UsageFilter::InUse;
        }
        // The Layers tab, searched.
        "library-layers" => {
            shell.navigate(tab_route(Layers), cx);
            shell
                .library
                .search
                .update(cx, |input, cx| input.set_value("changes", cx));
        }
        "library-traits" => {
            shell.navigate(tab_route(Themes), cx);
            shell
                .library
                .search
                .update(cx, |input, cx| input.set_value("glass", cx));
        }
        "library-previewing" | "library-previewing-layers" => {
            shell.navigate(tab_route(Themes), cx);
            shell.theme_set_base("nord", cx);
            shell.theme_add_layer("frosted-dock", cx);
            if name == "library-previewing-layers" {
                shell
                    .library
                    .search
                    .update(cx, |input, cx| input.set_value("changes", cx));
            }
        }
        "library-empty" => {
            adopt_library(shell, cx, |library| {
                if let Some(themes) = library["themes"].as_array_mut() {
                    themes.retain(|theme| {
                        theme["kind"] != "layer" && theme["provenance"]["source"] == "bundled"
                    });
                }
                library["active_theme"] = json!("gloof");
                library["active_layers"] = json!([]);
            });
            shell.navigate(tab_route(Themes), cx);
        }
        _ => return false,
    }
    true
}
