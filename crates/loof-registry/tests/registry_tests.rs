//! Exercises the public `Registry` API. Cross-checked the compiled registry against the legacy
//! CSS schema during its migration (`every_legacy_schema_token_is_the_alias_of_a_param`,
//! retired along with that schema file — the registry is now the sole
//! source of truth, so there is nothing left to cross-check it against).

#[cfg(feature = "json")]
use std::collections::HashMap;

use loof_registry::{Registry, Status};

#[test]
fn the_adr_305_tokens_exist_and_alias_their_common_module() {
    let registry = Registry;
    // The three separator opacities are gone: the transparency is the alpha of the colour.
    let separator_fields = [
        "width",
        "height",
        "background.color",
        "border.color",
        "border.width",
        "radius",
        "shadow.color",
        "shadow.blur",
    ];
    // The single-control Modules: corners, padding and hover.
    let common_fields = ["radius", "padding.right", "padding.left", "hover.color"];
    let icon_fields = [
        "enabled",
        "tint-color",
        "tint",
        "saturation",
        "brightness",
        "contrast",
        "grayscale",
    ];

    let mut expected: Vec<(String, String)> = Vec::new();
    for field in separator_fields {
        expected.push((
            format!("bar.modules.separator.{field}"),
            format!("modules.separator.{field}"),
        ));
        expected.push((
            format!("dock.modules.separator.{field}"),
            format!("modules.separator.{field}"),
        ));
    }
    for field in common_fields {
        for object in ["bar", "dock"] {
            expected.push((
                format!("{object}.modules.common.{field}"),
                format!("modules.common.{field}"),
            ));
        }
    }
    // The Bar's Applications follow the Bar's own treatment, not the module's root.
    for field in icon_fields {
        expected.push((
            format!("bar.modules.applications.icons.{field}"),
            format!("bar.app-icons.{field}"),
        ));
    }
    assert_eq!(expected.len(), 31);

    for (id, alias_of) in expected {
        let param = registry
            .param(&id)
            .unwrap_or_else(|| panic!("missing token: {id}"));
        assert_eq!(
            param.default,
            format!("{{{alias_of}}}"),
            "unexpected default for {id}"
        );
        assert_eq!(
            registry.inherits_from(&id),
            Some(param_id(&registry, &alias_of))
        );
    }
}

fn param_id(registry: &Registry, id: &str) -> &'static str {
    registry
        .param(id)
        .unwrap_or_else(|| panic!("id not found: {id}"))
        .id
}

#[test]
fn shape_radius_has_heirs() {
    let registry = Registry;
    assert!(!registry.heirs("shape.radius").is_empty());
}

#[test]
fn every_node_has_a_label_and_a_known_parent() {
    let registry = Registry;
    let root_ids: std::collections::HashSet<&str> = registry.roots().iter().map(|r| r.id).collect();
    for node in registry.nodes() {
        assert!(!node.label.is_empty(), "node without a label: {}", node.id);
        if let Some(parent) = node.parent {
            assert!(
                root_ids.contains(parent),
                "unknown root {parent} for {}",
                node.id
            );
        }
    }
}

#[test]
fn every_param_id_has_an_ids_constant() {
    // A sample is enough to cover the id -> constant transformation (all 454 are generated).
    assert_eq!(loof_registry::ids::SHAPE_RADIUS, "shape.radius");
    assert_eq!(
        loof_registry::ids::BAR_FRAME_RADIUS_TOP_LEFT,
        "bar.frame.radius.top-left"
    );
}

#[test]
#[cfg(feature = "json")]
fn json_export_parses_and_contains_every_id() {
    let registry = Registry;
    let value = registry.to_json();
    let text = serde_json::to_string(&value).expect("serialize");
    let reparsed: serde_json::Value = serde_json::from_str(&text).expect("reparse");
    let params = reparsed["params"].as_array().expect("params array");
    let ids: HashMap<&str, ()> = params
        .iter()
        .map(|p| (p["id"].as_str().expect("id string"), ()))
        .collect();
    for param in registry.params() {
        assert!(
            ids.contains_key(param.id),
            "id missing from the JSON: {}",
            param.id
        );
    }
    let nodes = reparsed["nodes"].as_array().expect("nodes array");
    assert_eq!(nodes.len(), registry.nodes().len());
}

/// The variation template adds fields to `Param` and `Node`, none of which
/// reaches the JSON of a parameter or node that does not use it, so the registry Settings receives
/// is unchanged until a root declares `objects`.
#[test]
#[cfg(feature = "json")]
fn the_template_fields_are_serialized_only_where_they_apply() {
    let json = Registry.to_json();
    let template_keys = [
        "objects",
        "object_defaults",
        "types",
        "generated_from",
        "object",
        "module_type",
    ];
    for param in json["params"].as_array().expect("params") {
        let id = param["id"].as_str().expect("id");
        let uses_template = param.get("objects").is_some()
            || param.get("types").is_some()
            || param.get("generated_from").is_some();
        if !uses_template {
            for key in template_keys {
                assert!(
                    param.get(key).is_none(),
                    "{id} serializes {key} for nothing"
                );
            }
        }
    }
    for node in json["nodes"].as_array().expect("nodes") {
        let id = node["id"].as_str().expect("id");
        if node.get("generated_from").is_none() {
            for key in ["object", "module_type"] {
                assert!(node.get(key).is_none(), "{id} serializes {key} for nothing");
            }
        }
    }
}

/// Whatever the template generates (nothing yet) is what its root declares: a variation
/// of a root with at least two objects, in one of them, a pure alias of the root unless the root
/// lists a default for that object, with the root's kind and bounds, under the object's prefix.
#[test]
fn every_generated_param_is_the_variation_its_root_declares() {
    let registry = Registry;
    for param in registry.params() {
        let Some(root_id) = param.generated_from else {
            assert!(
                param.object.is_none(),
                "{} has an object but no root",
                param.id
            );
            continue;
        };
        let root = registry
            .param(root_id)
            .unwrap_or_else(|| panic!("{}: root {root_id} is not declared", param.id));
        if let Some(module_type) = param.module_type {
            // The type axis: `modules.common.<rest>` -> `modules.<type>.<rest>`, a pure alias.
            assert!(param.object.is_none(), "{}: type and object", param.id);
            assert!(
                root.types.contains(&module_type),
                "{}: {module_type} not in {root_id}'s types",
                param.id
            );
            assert!(root.objects.is_empty() && root.generated_from.is_none());
            assert_eq!(
                Some(param.id),
                root_id
                    .strip_prefix("modules.common.")
                    .map(|rest| format!("modules.{module_type}.{rest}"))
                    .as_deref(),
                "{}: the id follows the type",
                param.id
            );
            assert_eq!(param.default, format!("{{{root_id}}}"), "{}", param.id);
            assert_eq!(
                (param.kind, param.min, param.max, param.step, param.level),
                (root.kind, root.min, root.max, root.step, root.level),
                "{}: copied from the base",
                param.id
            );
            assert_eq!(param.consumers, root.consumers, "{}", param.id);
            assert!(param.types.is_empty() && param.aliases.is_empty());
            continue;
        }
        let object = param.object.expect("a generated param names its object");
        assert!(
            root.objects.len() > 1,
            "{}: single-object roots generate nothing",
            param.id
        );
        assert!(
            root.objects.contains(&object),
            "{}: {object} not in {root_id}'s objects",
            param.id
        );
        assert!(
            root.generated_from.is_none(),
            "{root_id}: a root is not generated"
        );
        assert!(param.objects.is_empty() && param.object_defaults.is_none());
        let listed = root
            .object_defaults
            .and_then(|defaults| defaults.iter().find(|(name, _)| *name == object))
            .map(|(_, default)| *default);
        let alias = format!("{{{root_id}}}");
        assert_eq!(
            param.default,
            listed.unwrap_or(&alias),
            "{}: default",
            param.id
        );
        assert_eq!(
            (
                param.kind,
                param.min,
                param.max,
                param.step,
                param.level,
                param.document
            ),
            (
                root.kind,
                root.min,
                root.max,
                root.step,
                root.level,
                root.document
            ),
            "{}: copied from the root",
            param.id
        );
        assert!(
            registry
                .variations_of(root_id)
                .iter()
                .any(|v| v.id == param.id),
            "{}: missing from variations_of({root_id})",
            param.id
        );
    }
    for node in registry.nodes() {
        if let Some(root) = node.generated_from {
            assert!(
                registry.node(root).is_some(),
                "{}: root node {root} is not declared",
                node.id
            );
            assert_eq!(node.link, Some(root), "{}: links to its root node", node.id);
            assert!(
                node.object.is_some() != node.module_type.is_some(),
                "{}: names its object or its type, not both",
                node.id
            );
        }
    }
}

/// Keeps `crates/loof-settings-model/tests/fixtures/registry.json` — the fixture the Settings model
/// tests load to exercise the engine against the real registry — in sync with the compiled
/// registry. Regenerate with:
/// `cargo run -p loof-registry --features json --example registry_fixture`.
#[test]
#[cfg(feature = "json")]
fn registry_json_fixture_is_up_to_date() {
    let registry = Registry;
    let fresh = registry.to_json();
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixture_path = manifest_dir.join("../loof-settings-model/tests/fixtures/registry.json");
    let text = std::fs::read_to_string(&fixture_path).unwrap_or_else(|error| {
        panic!(
            "missing fixture {} ({error}) — regenerate with `cargo run -p loof-registry --features json --example registry_fixture`",
            fixture_path.display()
        )
    });
    let on_disk: serde_json::Value = serde_json::from_str(&text).expect("parse fixture JSON");
    assert_eq!(
        on_disk, fresh,
        "crates/loof-settings-model/tests/fixtures/registry.json is stale — regenerate with \
         `cargo run -p loof-registry --features json --example registry_fixture`"
    );
}

/// Keeps `docs/loof-reference.md` — the generated documentary replacement for the retired
/// config schema — in sync with the compiled
/// registry. Regenerate with: `cargo run -p loof-registry --example loof_reference`.
#[test]
fn reference_markdown_is_up_to_date() {
    let registry = Registry;
    let fresh = registry.reference_markdown();
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let doc_path = manifest_dir.join("../../docs/loof-reference.md");
    let on_disk = std::fs::read_to_string(&doc_path).unwrap_or_else(|error| {
        panic!(
            "missing doc {} ({error}) — regenerate with `cargo run -p loof-registry --example loof_reference`",
            doc_path.display()
        )
    });
    assert_eq!(
        on_disk, fresh,
        "docs/loof-reference.md is stale — regenerate with `cargo run -p loof-registry --example loof_reference`"
    );
}

#[test]
fn shell_background_material_is_reachable_without_a_direct_consumer() {
    let registry = Registry;
    let param = registry
        .param("shell.background.material")
        .expect("param declared");
    assert!(
        param.consumers.is_empty(),
        "this test assumes no direct consumer is declared for shell.background.material"
    );
    assert!(registry.is_reachable("shell.background.material"));
}

#[test]
fn effects_domain_params_are_theme_settings() {
    // A Theme carries its Effects' settings, so every Effect parameter is a Theme
    // setting, and all of them are in the registry, the recent Effects included.
    let registry = Registry;
    let mut effects = std::collections::BTreeSet::new();
    for param in registry.params() {
        if let Some(rest) = param.id.strip_prefix("effects.") {
            assert_eq!(
                param.document,
                loof_registry::Document::Theme,
                "Effect param outside the Theme document: {}",
                param.id
            );
            effects.insert(rest.split('.').next().unwrap_or(rest));
        }
    }
    for effect in [
        "systray-drag",
        "dock-app-response",
        "liquid",
        "dock-organic-motion",
        "surface-motion",
    ] {
        assert!(
            effects.contains(effect),
            "{effect} has no parameter: {effects:?}"
        );
    }
}

#[test]
fn material_and_glass_preset_choice_grids_declare_their_widget() {
    let registry = Registry;
    let material_ids = [
        "shell.background.material",
        "bar.background.material",
        "dock.background.material",
        "surfaces.common.background.material",
        "surfaces.flyout.background.material",
        "surfaces.overlay.background.material",
        "surfaces.panel.background.material",
    ];
    for id in material_ids {
        let param = registry
            .param(id)
            .unwrap_or_else(|| panic!("missing param: {id}"));
        assert_eq!(param.widget, Some("custom:material-grid"), "widget de {id}");
    }
    let preset = registry
        .param("shell.background.custom-glass.preset")
        .expect("declared param");
    assert_eq!(preset.widget, Some("custom:glass-preset-grid"));
}

#[test]
fn bar_frame_margin_and_radius_compose() {
    let registry = Registry;
    let margin = registry.node("bar.frame.margin").expect("node declared");
    assert_eq!(margin.compose, Some(loof_registry::Compose::Sides));
    let radius = registry.node("bar.frame.radius").expect("node declared");
    assert_eq!(radius.compose, Some(loof_registry::Compose::Corners));
}

/// A node shared between the Theme and config documents carries
/// its Module metadata (label/description/applies_to) once, and its `document = "theme"` and
/// `document = "config"` children coexist under the same id — the pre-registry config schema's
/// `[[module]]` catalog entry is now this one node instead of a separate flat table.
#[test]
fn modules_tray_is_shared_between_theme_and_config() {
    let registry = Registry;
    let node = registry
        .node("modules.tray")
        .expect("modules.tray node declared");
    assert_eq!(node.key, Some("systray"), "modules.tray's real Module type");
    assert_eq!(
        node.description,
        Some(
            "Native notification-area icons with shared pinning, ordering and inline overflow \
             in a Bar or Dock."
        )
    );
    assert_eq!(node.applies_to, Some("bar,dock"));

    let has_theme_child = registry
        .params()
        .iter()
        .any(|p| p.id.starts_with("modules.tray.") && p.document == loof_registry::Document::Theme);
    let has_config_child = registry.params().iter().any(|p| {
        p.id.starts_with("modules.tray.") && p.document == loof_registry::Document::Config
    });
    assert!(
        has_theme_child,
        "modules.tray should keep its Theme children (composed.*)"
    );
    assert!(
        has_config_child,
        "modules.tray should gain config children (collapsed, ...)"
    );

    for id in [
        "modules.tray.collapsed",
        "modules.tray.overflow-mode",
        "modules.tray.chevron-position",
    ] {
        let param = registry.param(id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(param.document, loof_registry::Document::Config);
        assert!(param.key.is_some(), "{id} needs a gloof.toml key");
    }
}

/// Every `document = "config"` param must carry `key` (its real `gloof.toml` name), never `live =
/// None` behaving ambiguously, and must not accidentally claim a Theme-only property
/// (`reference`/`effect_kind`, the Effect-reference mechanism).
#[test]
fn every_config_param_has_a_key_and_no_theme_only_property() {
    let registry = Registry;
    let mut seen = 0;
    for param in registry.params() {
        if param.document != loof_registry::Document::Config {
            continue;
        }
        seen += 1;
        assert!(
            param.key.is_some(),
            "config param without key: {}",
            param.id
        );
        assert!(
            !param.reference,
            "config param can't be a reference source: {}",
            param.id
        );
        assert!(
            param.effect_kind.is_none(),
            "config param can't declare effect_kind: {}",
            param.id
        );
    }
    assert!(
        seen > 0,
        "at least one config param should exist after the extraction"
    );
}

/// The running shell applies without a restart only Module options, which it pushes with
/// a new surface declaration, the composition of a surface (its zones), the Launcher, the
/// auto-hide, the handle and the place above or under the windows of a Dock, the auto-hide of a
/// Bar, the geometry of a Bar or a Dock, its name, presence
/// and screen, which the Save applies by relaunching the host alone, `fullscreen_saving`,
/// `hide_taskbar` and `customize_modifier`, and the inert keys nothing reads while it runs.
/// Any other surface property or root setting declared `live = true` would be promised live by
/// Settings and still need a restart.
#[test]
fn only_what_the_core_applies_is_live() {
    let live: Vec<&str> = Registry
        .params()
        .iter()
        .filter(|param| param.document == loof_registry::Document::Config)
        .filter(|param| param.live == Some(true))
        // The zones of a surface: `live_config` sets them aside from the comparison.
        .filter(|param| param.kind != loof_registry::Kind::ModuleList)
        .map(|param| param.id)
        .collect();
    assert!(!live.is_empty(), "the Previews of `applications` are live");
    for id in live {
        // The core applies these without a restart; any other live setting needs its own owner to
        // apply it first.
        // With its place above or under the windows, which the host applies at once.
        let dock_hiding = [
            "on-top",
            "auto-hide",
            "auto-hide-delay",
            "auto-hide-wake",
            "auto-hide-wake-delay",
            "collapsed-hint",
            "collapsed-hint-width",
            "collapsed-hint-fixed-width",
        ];
        let is_dock_hiding = id.strip_prefix("dock.").is_some_and(|name| {
            dock_hiding.contains(&name.strip_prefix("defaults.").unwrap_or(name))
        });
        // A Bar auto-hides like a Dock, without a handle or a place under the windows.
        let is_bar_hiding = id.strip_prefix("bar.").is_some_and(|name| {
            dock_hiding[1..5].contains(&name.strip_prefix("defaults.").unwrap_or(name))
        });
        // The geometry of a Bar or a Dock: the window moves at the preview, the band it reserves at
        // Save.
        let geometry = ["edge", "thickness", "reserved", "reserves-space"];
        let is_geometry = id
            .strip_prefix("dock.")
            .or_else(|| id.strip_prefix("bar."))
            .is_some_and(|name| geometry.contains(&name.strip_prefix("defaults.").unwrap_or(name)));
        // Its name, presence and screen: the Save relaunches the host alone with the new set of
        // surfaces.
        let is_relaunched = id
            .strip_prefix("dock.")
            .or_else(|| id.strip_prefix("bar."))
            .is_some_and(|name| ["name", "enabled", "monitor"].contains(&name));
        // Nothing reads these while the shell runs: the version of the document and the pins of a
        // Dock, read by a migration at startup.
        let is_inert = ["behavior.version", "dock.pinned"].contains(&id);
        assert!(
            (id.starts_with("modules.") && !id.starts_with("modules.common."))
                || id.starts_with("launcher.")
                || is_dock_hiding
                || is_bar_hiding
                || is_geometry
                || is_relaunched
                || is_inert
                || id == "behavior.fullscreen-saving"
                || id == "behavior.hide-taskbar"
                || id == "behavior.customize-modifier",
            "{id} is live but the core applies none of it without a restart"
        );
    }
}

/// A running shell applies every config param without a restart, or has nothing to apply of
/// it. `live = false` is left for an installed Module's options, which the registry does not hold.
#[test]
fn no_config_param_needs_a_restart() {
    let restarting: Vec<&str> = Registry
        .params()
        .iter()
        .filter(|param| param.document == loof_registry::Document::Config)
        .filter(|param| param.live != Some(true))
        .map(|param| param.id)
        .collect();
    assert!(restarting.is_empty(), "{restarting:?}");
}

/// The Roundness `scale` macro replaces settings.js's old hand-coded scaling
/// loop — its ratios must be exactly `shape.radius-sm`/`-lg`'s own registry default ÷
/// `shape.radius`'s (5px/8px and 20px/8px), the "rule" `build.rs` derives when a `scale` macro
/// declares no explicit `ratios`.
#[test]
fn roundness_scale_macro_has_the_registry_derived_ratios() {
    let registry = Registry;
    let macro_ = registry
        .macros()
        .iter()
        .find(|m| m.id == "shape.radius.scale")
        .expect("shape.radius.scale declared");
    assert_eq!(macro_.kind, "scale");
    assert_eq!(macro_.param, "shape.radius");
    assert!(registry.param(macro_.param).is_some());
    let targets: Vec<(&str, f64)> = macro_.targets.iter().map(|t| (t.id, t.ratio)).collect();
    assert_eq!(
        targets,
        vec![("shape.radius-sm", 0.625), ("shape.radius-lg", 2.5)]
    );
    for target in macro_.targets {
        assert!(
            registry.param(target.id).is_some(),
            "scale target must be a real param: {}",
            target.id
        );
    }
}

/// An app icon follows the treatment of the object it is on, then its module's own. Each
/// module's variation defaults to its object's `app-icons` namesake; the module's root is only read
/// once a Theme points the variations at it, so it says why nothing reads it by default. The idle
/// opacity, Applications' alone, keeps following the root.
#[test]
fn a_module_follows_the_icon_treatment_of_its_object_until_it_has_its_own() {
    let registry = Registry;
    let fields = [
        "enabled",
        "tint-color",
        "tint",
        "saturation",
        "brightness",
        "contrast",
        "grayscale",
    ];
    for object in ["bar", "dock"] {
        let node = registry
            .node(&format!("{object}.app-icons"))
            .unwrap_or_else(|| panic!("missing node: {object}.app-icons"));
        assert_eq!(node.label, "Icon treatment");
        assert_eq!(
            node.toggle,
            Some(format!("{object}.app-icons.enabled")).as_deref()
        );
        for module in ["applications", "tray"] {
            for field in fields {
                let id = format!("{object}.modules.{module}.icons.{field}");
                let param = registry
                    .param(&id)
                    .unwrap_or_else(|| panic!("missing variation: {id}"));
                assert_eq!(
                    param.default,
                    format!("{{{object}.app-icons.{field}}}"),
                    "{id}"
                );
                assert_eq!(param.consumers, [object], "{id} is read by its object");
                let root = registry
                    .param(&format!("modules.{module}.icons.{field}"))
                    .unwrap();
                assert!(
                    root.unused.is_some(),
                    "{}: says why nothing reads it",
                    root.id
                );
            }
            let id = format!("{object}.modules.{module}.adaptive-icon-contrast.enabled");
            assert_eq!(
                registry.param(&id).map(|p| p.default),
                Some(format!("{{{object}.adaptive-icon-contrast.enabled}}").as_str()),
                "{id}"
            );
        }
        assert_eq!(
            registry
                .param(&format!("{object}.modules.applications.icons.idle-opacity"))
                .map(|p| p.default),
            Some("{modules.applications.icons.idle-opacity}")
        );
    }
    // Active window stands in a Bar only: no variation, its root is read and follows the Bar.
    for field in fields {
        let id = format!("modules.active-window.icons.{field}");
        let param = registry.param(&id).unwrap();
        assert_eq!(param.default, format!("{{bar.app-icons.{field}}}"), "{id}");
        assert_eq!(param.consumers, ["bar"]);
        assert!(registry.param(&format!("bar.{id}")).is_none());
    }
}

/// The leading id and the values a `when` condition compares it with (`<id> == v`, `<id> != v`,
/// `<id> in [a, b]`, `<id> = v1 or v2`), whatever the grammar form.
fn when_target(expr: &str) -> (&str, Vec<&str>) {
    let body = expr.trim().trim_start_matches('!').trim();
    let id = body.split_whitespace().next().unwrap_or(body);
    let rest = body[id.len()..].trim();
    let values = if let Some(list) = rest.strip_prefix("in ") {
        list.trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split(',')
            .map(str::trim)
            .collect()
    } else if let Some(value) = rest.strip_prefix("==").or_else(|| rest.strip_prefix("!=")) {
        vec![value.trim()]
    } else if let Some(list) = rest.strip_prefix('=') {
        list.split(" or ").map(str::trim).collect()
    } else {
        Vec::new()
    };
    (id, values)
}

/// Every `when` of a parameter or of a node names an existing parameter, and compares
/// it only with values that parameter declares (a misspelt value would hide a setting for good).
#[test]
fn every_when_names_an_existing_id_and_only_declared_values() {
    let registry = Registry;
    let conditions = registry
        .params()
        .iter()
        .filter_map(|param| param.when.map(|when| (param.id, when)))
        .chain(
            registry
                .nodes()
                .iter()
                .filter_map(|node| node.when.map(|when| (node.id, when))),
        );
    let mut seen = 0;
    for (owner, when) in conditions {
        seen += 1;
        let (id, values) = when_target(when);
        let target = registry
            .param(id)
            .unwrap_or_else(|| panic!("{owner}: when \"{when}\" names an unknown id `{id}`"));
        if let Some(declared) = target.values {
            for value in values {
                assert!(
                    declared.contains(&value),
                    "{owner}: when \"{when}\" compares with `{value}`, which `{id}` does not declare ({declared:?})"
                );
            }
        }
    }
    assert!(
        seen > 30,
        "the registry's `when` conditions are read ({seen})"
    );
}

/// The compatibility matrix between a material and the settings the GPUI host really
/// renders for it, read in `loof-gpui-host` (`materials.rs`, `glass.rs`) and `loof-shell-native`
/// (`material_surface.rs`):
///
/// | setting                                       | off | wallpaper | blur | custom-glass | acrylic, thin, mica, mica-alt |
/// | --------------------------------------------- | --- | --------- | ---- | ------------ | ----------------------------- |
/// | tint color and opacity                        | yes | yes       | yes  | yes          | yes                           |
/// | blur radius (capture blur)                    | no  | no        | yes  | yes          | no                            |
/// | grain                                         | no  | yes       | yes  | yes          | yes                           |
/// | Custom Glass recipe and its preset            | no  | no        | no   | yes          | no                            |
/// | Neon contours, Chromatic motion               | no  | no        | no   | yes          | no                            |
/// | Bar glass under the pills (Bar only)          | no  | no        | yes  | yes          | no                            |
///
/// The system materials (Acrylic, Thin, Mica) are drawn by Windows: the host hands them no radius and
/// no recipe. Neon and Chromatic motion are two stages of the Custom Glass pipeline (`glass:
/// (material == CustomGlass).then_some(..)`). The conditions below are what the editor hides on.
#[test]
fn the_material_compatibility_conditions_follow_the_host() {
    let registry = Registry;
    let when_of = |id: &str| -> Option<&'static str> {
        registry
            .param(id)
            .map(|param| param.when)
            .or_else(|| registry.node(id).map(|node| node.when))
            .unwrap_or_else(|| panic!("`{id}` is neither a param nor a node"))
    };
    // Background settings of every surface that has its own material: shell, bar, dock, popups.
    for surface in [
        "shell",
        "bar",
        "dock",
        "surfaces.common",
        "surfaces.flyout",
        "surfaces.panel",
        "surfaces.overlay",
    ] {
        let material = format!("{surface}.background.material");
        assert_eq!(
            when_of(&format!("{surface}.background.blur-radius")),
            Some(format!("{material} in [blur, custom-glass]").as_str()),
            "{surface}: the capture blur radius is read by Custom Blur and Custom Glass only"
        );
        for id in ["background.grain.opacity", "background.grain.size"] {
            assert_eq!(
                when_of(&format!("{surface}.{id}")),
                Some(format!("{material} != off").as_str()),
                "{surface}.{id}: the decoration is painted over every material but \"No material\""
            );
        }
    }
    // Custom Glass only: the recipe and its preset, Neon contours, Chromatic motion.
    let custom_glass = "shell.background.material == custom-glass";
    for id in [
        "shell.background.custom-glass.preset",
        "shell.background.custom-glass.refraction",
        "shell.background.custom-glass.depth",
        "shell.background.custom-glass.curve",
        "shell.background.custom-glass.outer-ring",
        "shell.background.custom-glass.dispersion",
        "shell.background.custom-glass.magnify",
        "shell.background.custom-glass.saturation",
        "shell.background.custom-glass.light-floor",
        "shell.background.custom-glass.rim",
        "shell.background.custom-glass.rim-width",
        "shell.background.custom-glass.dark-edge",
        "shell.background.custom-glass.light-spill",
        "shell.background.custom-glass.inner-glow",
        "shell.background.custom-glass.inner-shade",
        "shell.neon",
        "shell.chromatic-motion",
    ] {
        assert_eq!(when_of(id), Some(custom_glass), "{id}");
    }
    // The Dock overrides Neon contours and Chromatic motion on its own material: the
    // same condition, read on the Dock's material rather than the Shell's.
    for id in ["dock.background.neon", "dock.background.chromatic-motion"] {
        assert_eq!(
            when_of(id),
            Some("dock.background.material == custom-glass"),
            "{id}"
        );
    }
    // The Bar's islands exist for the materials gloof computes only.
    assert_eq!(
        when_of("bar.background.islands"),
        Some("bar.background.material in [blur, custom-glass]")
    );
    // Every parameter under Neon or Chromatic motion is under a node that carries the condition
    // (a `when` on the node covers its whole subtree).
    for node in [
        "shell.neon",
        "shell.chromatic-motion",
        "dock.background.neon",
        "dock.background.chromatic-motion",
    ] {
        for param in registry
            .params()
            .iter()
            .filter(|param| param.id.starts_with(&format!("{node}.")))
            // The two settings of the patterns that act by fits show with those patterns only.
            .filter(|param| !param.id.ends_with(".frequency") && !param.id.ends_with(".intensity"))
        {
            assert!(
                param.when.is_none(),
                "{}: the condition lives on the node `{node}`",
                param.id
            );
        }
    }
}

/// No default value and no text the editor shows carries a raw CSS name (`var(--bg)`,
/// `--dock-frame-margin-bottom`, `theme.css`): inheritance is declared as `{id}`, and a description
/// names the setting in words. An Effect parameter is no exception.
#[test]
fn no_default_or_text_shows_a_raw_css_name() {
    let registry = Registry;
    let has_css_name = |text: &str| {
        let bytes = text.as_bytes();
        bytes
            .windows(3)
            .any(|window| window[0] == b'-' && window[1] == b'-' && window[2].is_ascii_alphabetic())
            || text.contains(".css")
    };
    let mut offenders = Vec::new();
    for param in registry.params() {
        if param.default.contains("var(--") {
            offenders.push(format!("{}: default `{}`", param.id, param.default));
        }
        for (field, text) in [
            ("label", Some(param.label)),
            ("description", param.description),
        ] {
            if let Some(text) = text.filter(|text| has_css_name(text)) {
                offenders.push(format!("{}: {field} `{text}`", param.id));
            }
        }
    }
    for node in registry.nodes() {
        for (field, text) in [
            ("label", Some(node.label)),
            ("description", node.description),
        ] {
            if let Some(text) = text.filter(|text| has_css_name(text)) {
                offenders.push(format!("{}: {field} `{text}`", node.id));
            }
        }
    }
    assert!(offenders.is_empty(), "{offenders:#?}");
}

/// The Dock's material and its tint are ONE node, `dock.background`, with ids that
/// follow the tree (an id is the place in the tree). The former `dock.frame.background.*` ids
/// stay as aliases, so a Theme or layer written under them migrates; the CSS names they carried
/// before still resolve to the same parameters.
#[test]
fn the_dock_material_and_tint_are_one_background_node() {
    let registry = Registry;
    let children = registry.children("dock.background");
    let param_ids: Vec<&str> = children.params.iter().map(|param| param.id).collect();
    for id in [
        "dock.background.material",
        "dock.background.blur-radius",
        "dock.background.color",
    ] {
        assert!(param_ids.contains(&id), "{id} sits in dock.background");
    }
    assert!(
        registry.node("dock.frame.background").is_none(),
        "the Dock has no second Background node under Frame"
    );
    assert!(
        registry
            .params()
            .iter()
            .all(|param| !param.id.starts_with("dock.frame.background.")),
        "no parameter is left under the former node"
    );
    let color = registry.param("dock.background.color").unwrap();
    assert_eq!(color.label, "Tint color");
    assert_eq!(color.default, "{shell.background.color}");
    assert_eq!(color.kind, loof_registry::Kind::Color);
    assert_eq!(color.consumers, ["dock"]);
    // The Dock has no layer opacity, the alpha of its tint is its transparency.
    assert!(registry.param("dock.background.opacity").is_none());
    // The ids are the same leaves the Shell, the Bar and every Surface use (`color`): the
    // node `link` pairs a parameter with its homonym in the Shell, and the Compare matrix lines the
    // rows of every Background up by leaf.
    for leaf in ["material", "blur-radius", "color"] {
        assert!(
            registry
                .param(&format!("shell.background.{leaf}"))
                .is_some()
                && registry.param(&format!("bar.background.{leaf}")).is_some(),
            "{leaf} is the same leaf under the Shell and the Bar"
        );
    }
    // The node still inherits the Shell background as a whole, and so does each tint parameter.
    assert_eq!(
        registry.inherits_from("dock.background"),
        Some("shell.background")
    );
    assert_eq!(
        registry.inherits_from("dock.background.color"),
        Some("shell.background.color")
    );
}

#[test]
fn a_renamed_id_is_an_alias_of_its_successor() {
    let registry = Registry;
    let former = "dock.frame.background.color";
    assert!(
        registry.param(former).is_none(),
        "{former} is no longer a live id"
    );
    assert_eq!(
        registry.renamed_to(former).map(|param| param.id),
        Some("dock.background.color")
    );
    // The CSS names the same parameters carried before still resolve (the retired Effect, user CSS).
    assert_eq!(
        registry
            .by_alias("--dock-frame-background-color")
            .map(|param| param.id),
        Some("dock.background.color")
    );
    // The first alias stays the CSS name: it is the name the style layers use for the parameter.
    assert_eq!(
        registry.param("dock.background.color").unwrap().aliases[0],
        "--dock-frame-background-color"
    );
}

/// Every former id points at a live parameter, and no former id is itself a live id or an alias of
/// two parameters: a renamed key can never loop or be ambiguous (the build refuses a duplicate alias;
/// this refuses a chain).
#[test]
fn former_ids_are_acyclic_unambiguous_and_resolve_to_live_parameters() {
    let registry = Registry;
    let mut seen = std::collections::HashSet::new();
    let mut count = 0;
    for (former, param) in registry.former_ids() {
        count += 1;
        assert!(
            seen.insert(former),
            "{former} is the alias of two parameters"
        );
        assert!(
            registry.param(former).is_none(),
            "{former} is a live id as well as the alias of {}",
            param.id
        );
        assert!(
            registry.renamed_to(param.id).is_none(),
            "{} is both a successor and a former id: a chain, not a rename",
            param.id
        );
    }
    assert!(count >= 2, "the Dock tint rename is declared ({count})");
}

/// Bar and Surfaces never split their material from their tint: the tint (`color`) already
/// sits in the same `<object>.background` node as the material, so there is nothing to merge there.
#[test]
fn the_bar_and_the_surfaces_already_keep_material_and_tint_in_one_node() {
    let registry = Registry;
    for object in [
        "bar",
        "surfaces.common",
        "surfaces.flyout",
        "surfaces.panel",
        "surfaces.overlay",
    ] {
        let node = format!("{object}.background");
        let children = registry.children(&node);
        let params: Vec<&str> = children.params.iter().map(|param| param.id).collect();
        for leaf in ["material", "color"] {
            let id = format!("{node}.{leaf}");
            assert!(params.contains(&id.as_str()), "{id} sits in {node}");
        }
        assert!(
            registry
                .node(&format!("{object}.frame.background"))
                .is_none(),
            "{object} has no second Background node under Frame"
        );
    }
}

/// The Dock overrides Neon contours and Chromatic motion of the Shell. Each Dock node
/// is a linked group under `dock.background` and each parameter defaults to its Shell homonym, so
/// without an override the Dock keeps the Shell's value (the Bar and the popups still read the Shell's
/// own).
#[test]
fn the_dock_neon_and_chromatic_motion_inherit_the_shell_ones() {
    let registry = Registry;
    for (shell_node, dock_node) in [
        ("shell.neon", "dock.background.neon"),
        ("shell.chromatic-motion", "dock.background.chromatic-motion"),
    ] {
        let node = registry.node(dock_node).expect("node declared");
        assert_eq!(node.link, Some(shell_node), "{dock_node}: link");
        assert_eq!(
            node.toggle.map(str::to_owned),
            Some(format!("{dock_node}.enabled")),
            "{dock_node}: toggle"
        );
        assert_eq!(registry.inherits_from(dock_node), Some(shell_node));
        let shell_prefix = format!("{shell_node}.");
        let mut mirrored = 0;
        for shell_param in registry
            .params()
            .iter()
            .filter(|param| param.id.starts_with(&shell_prefix))
        {
            let leaf = &shell_param.id[shell_prefix.len()..];
            let id = format!("{dock_node}.{leaf}");
            let dock_param = registry
                .param(&id)
                .unwrap_or_else(|| panic!("{id}: the Dock mirrors {}", shell_param.id));
            assert_eq!(
                dock_param.default,
                format!("{{{}}}", shell_param.id),
                "{id}: defaults to its Shell homonym"
            );
            assert_eq!(dock_param.kind, shell_param.kind, "{id}: kind");
            assert_eq!(
                dock_param.value_type, shell_param.value_type,
                "{id}: value type"
            );
            assert_eq!(dock_param.values, shell_param.values, "{id}: values");
            assert_eq!(dock_param.min, shell_param.min, "{id}: min");
            assert_eq!(dock_param.max, shell_param.max, "{id}: max");
            assert_eq!(dock_param.step, shell_param.step, "{id}: step");
            assert_eq!(dock_param.label, shell_param.label, "{id}: label");
            assert_eq!(dock_param.consumers, ["dock"], "{id}: the Dock reads it");
            assert!(
                !shell_param.consumers.contains(&"dock"),
                "{}: the Dock reads its own override now",
                shell_param.id
            );
            assert_eq!(registry.inherits_from(&id), Some(shell_param.id));
            mirrored += 1;
        }
        let dock_count = registry
            .params()
            .iter()
            .filter(|param| param.id.starts_with(&format!("{dock_node}.")))
            .count();
        assert_eq!(dock_count, mirrored, "{dock_node}: nothing the Shell lacks");
        assert!(mirrored >= 7, "{dock_node}: its settings ({mirrored})");
    }
}

/// `group` sorts a Module's options into Settings sections: the Applications Module declares its
/// four in reading order, every option belongs to one, and the reference names each section.
#[test]
fn applications_options_declare_their_settings_sections_in_reading_order() {
    let registry = Registry;
    let mut sections: Vec<&str> = Vec::new();
    for param in registry
        .params()
        .iter()
        .filter(|param| param.id.starts_with("modules.applications.") && param.key.is_some())
    {
        let group = param
            .group
            .unwrap_or_else(|| panic!("{} has no group", param.id));
        if sections.last() != Some(&group) {
            sections.push(group);
        }
    }
    assert_eq!(
        sections,
        ["Listing", "Window list", "Indicators", "Unpinning"]
    );
    assert_eq!(
        registry
            .param("modules.applications.unpin-delay")
            .and_then(|param| param.group),
        Some("Unpinning")
    );
    assert!(
        registry
            .reference_markdown()
            .contains("- Settings section: Unpinning\n")
    );
}

/// Only Module options carry a `group`, and a Module that groups some options lists the ungrouped
/// ones first (the same rule `build.rs` enforces, checked here on the compiled registry).
#[test]
fn only_module_options_are_grouped_and_ungrouped_ones_come_first() {
    let registry = Registry;
    let mut grouped_modules: Vec<&str> = Vec::new();
    for param in registry.params() {
        let owner = param.id.rsplit_once('.').map_or("", |(owner, _)| owner);
        match param.group {
            Some(group) => {
                assert!(
                    owner.starts_with("modules.") && param.key.is_some(),
                    "{} is not a Module option",
                    param.id
                );
                assert_ne!(group, "Options", "{}", param.id);
                if !grouped_modules.contains(&owner) {
                    grouped_modules.push(owner);
                }
            }
            None => assert!(
                param.key.is_none() || !grouped_modules.contains(&owner),
                "{} has no group after a grouped option",
                param.id
            ),
        }
    }
    assert!(grouped_modules.contains(&"modules.system-menu"));
}

/// `schemas/gloof.schema.json` is the JSON Schema of `gloof.toml` derived from the
/// registry's `document = "config"` params, for TOML editors. Regenerate with
/// `cargo run -p loof-registry --features json --example gloof_schema`.
#[test]
#[cfg(feature = "json")]
fn gloof_schema_is_up_to_date() {
    let fresh = Registry.config_json_schema_text();
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = manifest_dir.join("../../schemas/gloof.schema.json");
    let on_disk = std::fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "missing schema {} ({error}) - regenerate with `cargo run -p loof-registry --features json --example gloof_schema`",
            path.display()
        )
    });
    // Normalise the line endings: a Windows checkout may have converted the committed file.
    assert_eq!(
        on_disk.replace("\r\n", "\n"),
        fresh,
        "schemas/gloof.schema.json is out of date - regenerate with `cargo run -p loof-registry --features json --example gloof_schema`"
    );
}

/// The schema stays faithful to the registry: types, bounds, enums, defaults, and the shape the
/// core reads (`[defaults.*]`, `[[surface]]` per kind, Module entries).
#[test]
#[cfg(feature = "json")]
fn gloof_schema_mirrors_the_config_params() {
    let schema = Registry.config_json_schema();

    // Unknown keys are tolerated by the core, so no object forbids them.
    assert!(
        !Registry
            .config_json_schema_text()
            .contains("\"additionalProperties\": false")
    );

    // Root key straight from `behavior.*`.
    let saving = &schema["properties"]["fullscreen_saving"];
    assert_eq!(
        saving["enum"],
        serde_json::json!(["normal", "economy", "standby"])
    );
    assert_eq!(saving["default"], "economy");
    assert_eq!(schema["properties"]["hide_taskbar"]["type"], "boolean");

    // `[defaults.dock]`: integer with bounds and a numeric default.
    let delay =
        &schema["properties"]["defaults"]["properties"]["dock"]["properties"]["auto_hide_delay"];
    assert_eq!(delay["type"], "integer");
    assert_eq!(delay["minimum"], 0);
    assert_eq!(delay["maximum"], 60000);
    assert_eq!(delay["default"], 800);

    // `[[surface]]`: the kind-specific definition carries the kind's own enum and default.
    let surface = &schema["definitions"]["surface"];
    assert_eq!(surface["required"], serde_json::json!(["type"]));
    let then = |kind: usize| &surface["allOf"][kind]["then"]["properties"];
    assert_eq!(
        then(0)["edge"]["enum"],
        serde_json::json!(["top", "bottom"])
    );
    assert_eq!(then(0)["edge"]["default"], "top");
    assert_eq!(then(1)["edge"]["default"], "bottom");
    assert_eq!(then(1)["thickness"]["default"], 110);
    // The merged top-level definition accepts both kinds' edges and carries no single default.
    assert_eq!(
        surface["properties"]["edge"]["enum"],
        serde_json::json!(["top", "bottom", "left", "right"])
    );
    assert!(surface["properties"]["edge"].get("default").is_none());
    assert_eq!(surface["properties"]["reserved"]["minimum"], 0);

    // Module entries: a bare type name or a table; options per type, under the real type name
    // (`systray`, not the Theme id `tray`).
    let object = &schema["definitions"]["moduleObject"];
    let types = object["properties"]["type"]["enum"]
        .as_array()
        .expect("enum");
    assert!(types.contains(&"systray".into()) && !types.contains(&"tray".into()));
    assert!(types.contains(&"active_window".into()));
    let datetime = &schema["definitions"]["moduleOptions_datetime"]["properties"]["blocks"];
    assert_eq!(datetime["type"], "array");
    assert_eq!(datetime["maxItems"], 32);
    assert!(datetime["items"]["enum"].as_array().expect("enum").len() > 10);
    // An option nothing reads any more is not in the schema.
    assert!(
        schema["definitions"]["moduleOptions_notifications"]["properties"]
            .get("width")
            .is_none()
    );

    // Every `document = "config"` param shows up under its `gloof.toml` key somewhere.
    let text = Registry.config_json_schema_text();
    for param in Registry
        .params()
        .iter()
        .filter(|p| p.document == loof_registry::Document::Config)
    {
        let key = param
            .key
            .unwrap_or_else(|| param.id.rsplit('.').next().expect("segment"));
        assert!(
            text.contains(&format!("\"{key}\"")),
            "{} missing from the schema",
            param.id
        );
    }
}

/// The Bar chips are the base `modules.common.chip.*` and, for each of
/// the 24 module types that have one, `modules.<type>.chip.*` generated from it by the type axis of the
/// template. The factory values are those of the former `bar.chips.*`, to the letter, colours with
/// their alpha (the chip has no opacity); a type is a pure alias of the base; the structural
/// Separator and Spacer have no chip; the inset belongs to the base alone so that the chips stay
/// aligned. The base is the one `modules.common` node, which also carries the shape and hover of a
/// single-control Module that the Bar and the Dock override.
#[test]
fn the_chip_is_a_part_of_twenty_four_module_types_with_the_factory_values_of_the_bar_chips() {
    let registry = Registry;
    const TYPES: [&str; 24] = [
        "applications",
        "tray",
        "start",
        "system-menu",
        "datetime",
        "brand",
        "label",
        "active-window",
        "notifications",
        "cpu",
        "ram",
        "disk",
        "net",
        "bat",
        "vol",
        "media",
        "windows-update",
        "privacy",
        "language",
        "mic",
        "gpu",
        "bluetooth",
        "brightness",
        "weather",
    ];
    // (property, factory value, the id it had as `bar.chips.<former>`)
    let properties = [
        ("enabled", "0", "enabled"),
        (
            "background.color",
            "color-mix(in srgb, {palette.plane.raised} 82%, transparent)",
            "background.color",
        ),
        ("border.color", "{palette.border.subtle}", "border.color"),
        ("border.width", "1px", "border.width"),
        ("radius", "{shape.radius-pill}", "radius"),
        (
            "shadow.color",
            "color-mix(in srgb, #000000 24%, transparent)",
            "shadow.color",
        ),
        ("shadow.blur", "16px", "shadow.blur"),
        ("shadow.y", "4px", "shadow.y"),
        ("padding.right", "10px", "padding.right"),
        ("padding.left", "10px", "padding.left"),
        // The Bar's text color, which resolves to `palette.text.default` by default.
        ("text.color", "{bar.composed.text}", "text-color"),
    ];
    for (property, default, former) in properties {
        let base_id = format!("modules.common.chip.{property}");
        let base = registry
            .param(&base_id)
            .unwrap_or_else(|| panic!("{base_id} is declared"));
        assert_eq!(base.default, default, "{base_id}: factory value");
        assert_eq!(base.types, TYPES, "{base_id}: the types, in order");
        assert_eq!(base.consumers, ["bar"], "{base_id}: read by the Bar");
        assert!(
            base.aliases
                .contains(&format!("bar.chips.{former}").as_str()),
            "{base_id}: answers to its former id"
        );
        assert_eq!(
            registry
                .renamed_to(&format!("bar.chips.{former}"))
                .map(|p| p.id),
            Some(base.id)
        );
        for module_type in TYPES {
            let id = format!("modules.{module_type}.chip.{property}");
            let variation = registry
                .param(&id)
                .unwrap_or_else(|| panic!("{id} is generated"));
            assert_eq!(variation.default, format!("{{{base_id}}}"), "{id}: alias");
            assert_eq!(variation.module_type, Some(module_type), "{id}");
            assert_eq!(variation.generated_from, Some(base.id), "{id}");
            assert_eq!(variation.consumers, ["bar"], "{id}");
            assert_eq!(variation.document, base.document, "{id}");
        }
        for structural in ["separator", "spacer"] {
            let id = format!("modules.{structural}.chip.{property}");
            assert!(registry.param(&id).is_none(), "{id}: structural, no chip");
        }
    }
    // The vertical inset is the base's alone: every chip shares the height of the band.
    let inset = registry.param("modules.common.chip.size.inset").unwrap();
    assert_eq!((inset.default, inset.types.len()), ("4px", 0));
    assert!(inset.aliases.contains(&"bar.chips.inset"));
    assert!(registry.param("modules.cpu.chip.size.inset").is_none());
    // The glass under the chips is a setting of the Bar glass.
    let islands = registry.param("bar.background.islands").unwrap();
    assert!(islands.aliases.contains(&"bar.chips.islands"));
    // `common` is the reserved base, not one of the 26 module types: no Module catalog entry.
    let common = registry.node("modules.common").unwrap();
    assert_eq!(common.description, None);
    // One node for both families: the chip part, and the shape and hover of a single-control
    // Module, which have no per-type version and which each object overrides.
    let children = registry.children("modules.common");
    let child_ids: Vec<&str> = children
        .params
        .iter()
        .map(|param| param.id)
        .chain(children.nodes.iter().map(|node| node.id))
        .collect();
    for id in [
        "modules.common.radius",
        "modules.common.padding",
        "modules.common.hover",
        "modules.common.chip",
    ] {
        assert!(
            child_ids.contains(&id),
            "{id} under modules.common: {child_ids:?}"
        );
    }
    for (id, default) in [
        ("modules.common.radius", "{shape.radius}"),
        ("modules.common.padding.left", "{shape.spacing.2}"),
        ("modules.common.padding.right", "{shape.spacing.2}"),
        (
            "modules.common.hover.color",
            "color-mix(in srgb, {palette.text.default} 8%, transparent)",
        ),
    ] {
        assert_eq!(registry.param(id).map(|p| p.default), Some(default), "{id}");
        assert!(registry.param(id).unwrap().types.is_empty(), "{id}");
        let rest = id.strip_prefix("modules.common.").unwrap();
        assert!(registry.param(&format!("modules.cpu.{rest}")).is_none());
        for object in ["bar", "dock"] {
            let heir = format!("{object}.modules.common.{rest}");
            assert_eq!(
                registry.param(&heir).map(|p| p.default),
                Some(format!("{{{id}}}").as_str()),
                "{heir} inherits the common value"
            );
            assert_eq!(registry.inherits_from(&heir), Some(id), "{heir}");
        }
    }
    for object in ["bar", "dock"] {
        let node = format!("{object}.modules.common");
        assert_eq!(
            registry.node(&node).and_then(|n| n.link),
            Some("modules.common"),
            "{node} follows the one common node"
        );
    }
    // Each type's page hangs from the base's: the chip node links to it.
    let chip = registry.node("modules.cpu.chip").unwrap();
    assert_eq!(chip.link, Some("modules.common.chip"));
    assert_eq!(chip.toggle, Some("modules.cpu.chip.enabled"));
    assert_eq!(chip.module_type, Some("cpu"));
}

// ── Carve's funnel: summaries, states, search terms and the Popups labels ─────────

/// Every id a node's (or a state's) `summary` lists resolves to a simple, active Theme param under
/// the node, in `palette.*`, or, on an object, in the variations it keeps of what all the modules
/// share (`dock.modules.common.hover.color` under `dock.items`), within the cap:
/// `build.rs` enforces it, this keeps the compiled registry honest if the build rule ever loosens.
#[test]
fn every_summary_id_resolves() {
    let registry = Registry;
    let check = |what: String, node_id: &str, ids: &[&str]| {
        assert!(ids.len() <= loof_registry::SUMMARY_MAX, "{what}: too long");
        for id in ids {
            let param = registry
                .param(id)
                .unwrap_or_else(|| panic!("{what}: unknown param {id}"));
            assert_eq!(
                param.document,
                loof_registry::Document::Theme,
                "{what}: {id}"
            );
            assert_eq!(param.level, loof_registry::Level::Simple, "{what}: {id}");
            assert_eq!(param.status, Status::Active, "{what}: {id}");
            let object = node_id.split('.').next().unwrap_or_default();
            assert!(
                id.starts_with(&format!("{node_id}."))
                    || id.starts_with("palette.")
                    || id.starts_with(&format!("{object}.modules.common.")),
                "{what}: {id} is outside {node_id}"
            );
        }
    };
    let mut with_summary = 0;
    for node in registry.nodes() {
        with_summary += usize::from(!node.summary.is_empty());
        check(format!("summary of {}", node.id), node.id, node.summary);
        for state in node.states {
            check(
                format!("state {} of {}", state.id, node.id),
                node.id,
                state.summary,
            );
        }
    }
    assert!(
        with_summary > 30,
        "only {with_summary} nodes have a summary"
    );
    // The Dock's tile lists the hover of the modules it wears it for, right after its
    // radius; what all the modules share lists its shape and hover, the chip being a part of its own.
    let items = registry.node("dock.items").unwrap();
    assert_eq!(
        items.summary[..2],
        ["dock.items.radius", "dock.modules.common.hover.color"]
    );
    let shared = registry.node("modules.common").unwrap();
    assert_eq!(
        shared.summary,
        [
            "modules.common.radius",
            "modules.common.padding.right",
            "modules.common.hover.color"
        ]
    );
}

/// The objects Carve opens on: the Dock shows its seven levers, in the order a user reaches for
/// them, and the other objects have a short list too.
#[test]
fn the_objects_have_their_summary() {
    let registry = Registry;
    let dock = registry.node("dock").expect("dock node");
    assert_eq!(
        dock.summary,
        [
            "dock.frame.radius.top-left",
            "dock.background.material",
            "dock.background.color",
            "dock.frame.border.color",
            "dock.items.icon-size",
            "dock.frame.extent",
            "dock.frame.margin.bottom",
        ]
    );
    for id in ["bar", "surfaces", "surfaces.flyout", "modules.common"] {
        let node = registry.node(id).unwrap_or_else(|| panic!("node {id}"));
        assert!(!node.summary.is_empty(), "{id} has no summary");
    }
    // The parts of the Dock and of a Flyout, where the funnel goes down.
    for id in [
        "dock.background",
        "dock.frame",
        "dock.items",
        "dock.modules.applications",
        "dock.modules.tray",
        "surfaces.flyout.background",
        "surfaces.flyout.frame",
        "surfaces.flyout.geometry",
    ] {
        let node = registry.node(id).unwrap_or_else(|| panic!("node {id}"));
        assert!(!node.summary.is_empty(), "{id} has no summary");
    }
}

/// A chip is declared once on `modules.common.chip`; each module type's chip carries the same list
/// on its own ids.
#[test]
fn a_module_chip_carries_the_summary_of_its_base_on_its_own_ids() {
    let registry = Registry;
    let base = registry.node("modules.common.chip").expect("base chip");
    let cpu = registry.node("modules.cpu.chip").expect("cpu chip");
    assert_eq!(base.summary.len(), 5);
    let expected: Vec<String> = base
        .summary
        .iter()
        .map(|id| id.replacen("modules.common.", "modules.cpu.", 1))
        .collect();
    assert_eq!(cpu.summary, expected);
}

#[test]
fn dock_items_have_an_attention_state() {
    let registry = Registry;
    let items = registry.node("dock.items").expect("dock.items");
    let [attention] = items.states else {
        panic!("dock.items declares {} states", items.states.len());
    };
    assert_eq!(attention.id, "attention");
    assert_eq!(attention.label, "Attention");
    assert_eq!(
        attention.phrase,
        "In Attention, the icon calls in the Attention color, unless the Dock app response Effect sets its own"
    );
    assert_eq!(attention.summary, ["palette.primary.200"]);
    assert_eq!(
        registry.param("palette.primary.200").map(|p| p.label),
        Some("Attention")
    );
}

#[test]
fn the_summary_params_carry_search_terms() {
    let registry = Registry;
    let terms = |id: &str| registry.param(id).expect(id).search_terms;
    // The Dock's radius is a block of corners: its words are the node's.
    let radius = registry
        .node("dock.frame.radius")
        .expect("dock.frame.radius");
    assert!(radius.search_terms.contains(&"corners"));
    assert!(radius.search_terms.contains(&"rounded"));
    // The transparency of a background is the alpha of its tint, found under that word.
    assert!(terms("dock.background.color").contains(&"transparency"));
    assert!(terms("shell.background.color").contains(&"transparency"));
    // A variation of a type-axis base carries the base's terms.
    assert!(terms("modules.cpu.chip.radius").contains(&"rounded"));
    assert!(
        registry
            .node("dock")
            .expect("dock")
            .search_terms
            .contains(&"taskbar")
    );
}

/// The Bar's text color is a setting of the Bar's page, and the chips follow it.
#[test]
fn the_text_color_of_the_bar_is_on_its_page_and_the_chips_follow_it() {
    let registry = Registry;
    let text = registry
        .param("bar.composed.text")
        .expect("bar.composed.text");
    assert_eq!(text.label, "Text color");
    assert_eq!(text.level, loof_registry::Level::Simple);
    assert!(!text.derived, "a setting of its own, not a derived value");
    assert!(text.search_terms.contains(&"font color"));
    assert!(
        registry
            .node("bar")
            .expect("bar")
            .summary
            .contains(&"bar.composed.text"),
        "listed on the Bar's own page"
    );
    // No other key of `bar.composed` comes out with it.
    for id in [
        "bar.composed.muted-text",
        "bar.composed.accent",
        "bar.composed.background",
    ] {
        assert_eq!(
            registry.param(id).expect(id).level,
            loof_registry::Level::Advanced,
            "{id}"
        );
    }
    assert_eq!(
        registry
            .param("modules.common.chip.text.color")
            .unwrap()
            .default,
        "{bar.composed.text}"
    );
}

/// The popups take the Bar's three colors, with the Bar's labels and levels: All popups holds
/// them, following the palette, and each surface follows All popups.
#[test]
fn the_popups_have_the_ink_of_the_bar_and_each_surface_follows_all_popups() {
    let registry = Registry;
    let defaults = [
        ("text", "{palette.semantic.text}"),
        ("muted-text", "{palette.semantic.text-muted}"),
        ("accent", "{palette.primary.500}"),
    ];
    for (ink, palette) in defaults {
        let bar = registry
            .param(&format!("bar.composed.{ink}"))
            .expect("the Bar's");
        for layer in ["common", "flyout", "panel", "overlay"] {
            let id = format!("surfaces.{layer}.composed.{ink}");
            let param = registry.param(&id).expect(&id);
            assert_eq!(param.label, bar.label, "{id}");
            assert_eq!(param.level, bar.level, "{id}");
            assert_eq!(param.status, Status::Active, "{id}");
            assert!(!param.derived, "{id}");
            let expected = if layer == "common" {
                palette.to_owned()
            } else {
                format!("{{surfaces.common.composed.{ink}}}")
            };
            assert_eq!(param.default, expected, "{id}");
            // The host reads each surface's; All popups reaches it through them.
            assert_eq!(param.consumers.is_empty(), layer == "common", "{id}");
        }
    }
    for (node, text) in [
        ("surfaces", "surfaces.common.composed.text"),
        ("surfaces.common", "surfaces.common.composed.text"),
        ("surfaces.flyout", "surfaces.flyout.composed.text"),
        ("surfaces.panel", "surfaces.panel.composed.text"),
        ("surfaces.overlay", "surfaces.overlay.composed.text"),
    ] {
        assert!(
            registry.node(node).expect(node).summary.contains(&text),
            "{node} lists its text color on its page"
        );
    }
}

/// Of the `composed` keys the host reads, the Bar's and the Dock's own muted text and accent
/// are settings (listed in All settings); the others are derived from settings and never listed.
#[test]
fn the_composed_levers_are_settings_and_the_plumbing_is_derived() {
    let registry = Registry;
    for id in [
        "bar.composed.muted-text",
        "bar.composed.accent",
        "dock.composed.muted-text",
    ] {
        assert!(!registry.param(id).expect(id).derived, "{id}");
    }
    for id in [
        "bar.composed.background",
        "bar.composed.chip-background",
        "dock.frame.composed.background",
        "dock.frame.composed.shadow",
        "dock.items.composed.background",
    ] {
        assert!(registry.param(id).expect(id).derived, "{id}");
    }
    // The Dock reads the radius of each corner and the width of each side itself, the
    // composed border and radius that fed it left the registry.
    for id in [
        "dock.frame.composed.border",
        "dock.frame.composed.radius",
        "dock.frame.composed.radius-fallback",
    ] {
        assert!(registry.param(id).is_none(), "{id}");
    }
}

/// A text size for every module that draws text, and each type follows All modules.
#[test]
fn the_text_size_of_a_module_follows_all_modules_unless_set() {
    let registry = Registry;
    let common = registry
        .param("modules.common.text-size")
        .expect("modules.common.text-size");
    assert_eq!(common.default, "13px", "the size the Bar always drew");
    assert_eq!(common.consumers, ["bar"]);
    assert_eq!((common.min, common.max), (Some(8.), Some(20.)));
    for module_type in common.types {
        let id = format!("modules.{module_type}.text-size");
        let param = registry.param(&id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(param.default, "{modules.common.text-size}", "{id}");
        assert_eq!(param.label, "Text size", "{id}");
        assert_eq!(param.level, loof_registry::Level::Simple, "{id}");
    }
    assert!(common.types.contains(&"datetime"));
    // A module that draws no text has none.
    assert!(registry.param("modules.tray.text-size").is_none());
}

/// Five labels, keys unchanged.
#[test]
fn the_popups_vocabulary_is_in_the_labels() {
    let registry = Registry;
    let node_label = |id: &str| registry.node(id).expect(id).label;
    assert_eq!(node_label("bar"), "Bar");
    assert_eq!(node_label("surfaces"), "Popups");
    assert_eq!(node_label("surfaces.common"), "All popups");
    assert_eq!(node_label("effects.surface-motion"), "Popup motion");
    let root = |id: &str| {
        registry
            .roots()
            .iter()
            .find(|root| root.id == id)
            .unwrap_or_else(|| panic!("root {id}"))
            .label
    };
    assert_eq!(root("shell"), "Shared background");
    assert_eq!(root("surfaces"), "Popups");
}

/// The new fields are serialized only where a node or param declares them.
#[test]
#[cfg(feature = "json")]
fn the_funnel_fields_are_serialized_only_where_declared() {
    let json = Registry.to_json();
    let dock = json["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["id"] == "dock.items")
        .expect("dock.items");
    assert_eq!(dock["states"][0]["id"], "attention");
    assert_eq!(dock["summary"].as_array().expect("summary").len(), 8);
    for node in json["nodes"].as_array().expect("nodes") {
        for key in ["summary", "states", "search_terms"] {
            if let Some(value) = node.get(key) {
                assert!(
                    !value.as_array().expect("array").is_empty(),
                    "{} serializes an empty {key}",
                    node["id"]
                );
            }
        }
    }
    for param in json["params"].as_array().expect("params") {
        if let Some(value) = param.get("search_terms") {
            assert!(
                !value.as_array().expect("array").is_empty(),
                "{} serializes empty search_terms",
                param["id"]
            );
        }
    }
}
