//! The model accepts the JSON that `loof-registry` actually produces, not just the JS's frozen
//! fixture: every `Kind` has a widget, and the Theme tree builds on the compiled registry.

use loof_settings_model::Registry;
use loof_settings_model::engine::{self, TreeLevel, TreeOptions, Values};

fn compiled() -> (serde_json::Value, Registry) {
    let json = loof_registry::Registry.to_json();
    let registry = Registry::from_value(&json).expect("the compiled registry deserializes");
    (json, registry)
}

#[test]
fn the_compiled_registry_deserializes_with_every_table_intact() {
    let (json, registry) = compiled();
    for (key, count) in [
        ("params", registry.params().len()),
        ("nodes", registry.nodes().len()),
        ("roots", registry.roots().len()),
        ("macros", registry.macros().len()),
        ("facets", registry.facets().len()),
    ] {
        assert_eq!(json[key].as_array().unwrap().len(), count, "{key}");
    }
}

#[test]
fn every_declared_kind_serialization_has_a_widget() {
    let (_, registry) = compiled();
    for param in registry.params() {
        assert!(
            engine::WIDGET_KINDS.contains(&param.kind.as_str()),
            "kind \"{}\" (param {}) missing from WIDGET_KINDS",
            param.kind,
            param.id
        );
        engine::widget_for(param).unwrap();
    }
}

#[test]
fn the_theme_and_config_trees_build_on_the_compiled_registry() {
    let (_, registry) = compiled();
    for document in ["theme", "config", "effect"] {
        let tree = engine::build_tree(
            &registry,
            TreeOptions {
                document,
                level: TreeLevel::Advanced,
            },
        );
        assert!(!tree.is_empty(), "{document}");
    }
    // Every `when` of the real registry evaluates on the defaults, config included.
    let lookup = |id: &str| {
        engine::resolve(&registry, &Values::new(), id).map(|resolved| Some(resolved.value))
    };
    for param in registry.params() {
        if let Some(when) = param.when.as_deref() {
            engine::evaluate_when(when, &lookup)
                .unwrap_or_else(|error| panic!("{} : {error}", param.id));
        }
    }
}

/// The registry the core sends carries `reference` and `effect_kind`: the list of tokens that
/// Settings computes is the one the core's `theme_token_registry` will validate (same filter, same
/// names).
#[test]
fn the_compiled_registry_gives_the_theme_tokens_the_core_accepts() {
    use loof_settings_model::effect_tokens::theme_tokens;
    use loof_settings_model::effects::ParamKind;

    let (_, registry) = compiled();
    let tokens = theme_tokens(&registry);
    let expected: Vec<&str> = loof_registry::Registry
        .params()
        .iter()
        .filter(|param| param.reference)
        .filter(|param| {
            matches!(
                param.effect_kind,
                Some(
                    "radius"
                        | "blur"
                        | "border_width"
                        | "material_opacity"
                        | "border_opacity"
                        | "shadow_opacity"
                )
            ) || matches!(param.kind, loof_registry::Kind::Color)
        })
        .filter_map(|param| param.aliases.first().copied())
        .collect();
    let names: Vec<&str> = tokens.iter().map(|token| token.name.as_str()).collect();
    assert_eq!(names, expected);
    assert!(names.len() > 20, "{names:?}");
    let kind_of = |name: &str| {
        tokens
            .iter()
            .find(|token| token.name == name)
            .map(|t| t.kind)
    };
    assert_eq!(kind_of("--primary-200"), Some(ParamKind::Color));
    assert_eq!(kind_of("--radius"), Some(ParamKind::Radius));
    assert_eq!(kind_of("--blur"), Some(ParamKind::Blur));
    assert_eq!(
        kind_of("--material-opacity"),
        Some(ParamKind::MaterialOpacity)
    );
    assert_eq!(
        kind_of("--material-border-width"),
        Some(ParamKind::BorderWidth)
    );
}

/// Gloofy (the `brand` Module) chooses what a left and a right click open, from the registry
/// alone, on the Bar as on the Dock. The former `open_settings` is not Settings' to read:
/// the core hands over a configuration where it is the left click already.
#[test]
fn gloofy_offers_what_its_clicks_open_from_the_registry_alone() {
    use loof_settings_model::config_schema::ConfigSchema;
    use loof_settings_model::nav::ObjectKind;
    use loof_settings_model::objects::{Field, module_fields};
    use serde_json::json;

    let (_, registry) = compiled();
    let schema = ConfigSchema::from_registry(&registry);
    let choices = [
        ("none", "Nothing"),
        ("settings", "Settings"),
        ("carve", "Customize"),
        ("start_menu", "Start menu"),
        ("launcher", "Launcher"),
    ]
    .map(|(value, label)| (value.to_owned(), label.to_owned()));
    for surface in [ObjectKind::StatusBar, ObjectKind::Dock] {
        let fields = module_fields(&registry, &schema, &json!({}), "brand", None, Some(surface));
        assert!(
            fields.iter().all(|field| field.key != "open_settings"),
            "{surface:?}"
        );
        let field = |key: &str| fields.iter().find(|field| field.key == key).unwrap();
        let left = field("left_click");
        assert_eq!(left.id, "modules.brand.left-click");
        assert_eq!(left.kind, "enum");
        assert_eq!(left.choices, choices);
        assert_eq!(left.inherited, Some(json!("settings")));
        let right = field("right_click");
        assert_eq!(right.id, "modules.brand.right-click");
        assert_eq!(right.choices, choices);
        assert_eq!(right.inherited, Some(json!("none")));
    }
    let left_of = |occurrence: serde_json::Value, config: serde_json::Value| -> Field {
        module_fields(
            &registry,
            &schema,
            &config,
            "brand",
            occurrence.as_object(),
            Some(ObjectKind::StatusBar),
        )
        .into_iter()
        .find(|field| field.key == "left_click")
        .unwrap()
    };
    let carve = left_of(json!({ "type": "brand", "left_click": "carve" }), json!({}));
    assert_eq!(carve.explicit, Some(json!("carve")));
    let former = left_of(
        json!({ "type": "brand", "open_settings": false }),
        json!({}),
    );
    assert_eq!(former.explicit, None);
    let defaults = left_of(
        json!({ "type": "brand" }),
        json!({ "defaults": { "modules": { "brand": { "left_click": "none" } } } }),
    );
    assert_eq!(defaults.inherited, Some(json!("none")));
}

/// The Start module's `click` option comes out of the registry like any other option, with
/// no code of its own in Settings: a closed choice of two, the Start menu by default.
#[test]
fn the_start_module_offers_what_a_click_opens_from_the_registry_alone() {
    use loof_settings_model::config_schema::ConfigSchema;
    use loof_settings_model::nav::ObjectKind;
    use loof_settings_model::objects::module_fields;
    use serde_json::json;

    let (_, registry) = compiled();
    let schema = ConfigSchema::from_registry(&registry);
    for surface in [ObjectKind::StatusBar, ObjectKind::Dock] {
        let fields = module_fields(&registry, &schema, &json!({}), "start", None, Some(surface));
        let keys: Vec<&str> = fields.iter().map(|field| field.key.as_str()).collect();
        assert_eq!(keys, ["click"], "{surface:?}");
        let click = fields.iter().find(|field| field.key == "click").unwrap();
        assert_eq!(click.id, "modules.start.click");
        assert_eq!(click.kind, "enum");
        assert_eq!(
            click.choices,
            [
                ("start_menu".to_owned(), "Start menu".to_owned()),
                ("launcher".to_owned(), "Launcher".to_owned())
            ]
        );
        assert_eq!(click.inherited, Some(json!("start_menu")));
        assert!(click.explicit.is_none());
    }
    // An occurrence that chose the Launcher writes `click`, and the field reads it back.
    let occurrence = json!({ "type": "start", "click": "launcher" });
    let fields = module_fields(
        &registry,
        &schema,
        &json!({}),
        "start",
        occurrence.as_object(),
        Some(ObjectKind::Dock),
    );
    let click = fields.iter().find(|field| field.key == "click").unwrap();
    assert_eq!(click.explicit, Some(json!("launcher")));
}

/// Carve's funnel: the model keeps the summary, the states and the search terms the
/// compiled registry declares, and every id of a summary resolves to a simple Theme param under
/// its node, in `palette.*`, or, on an object's node, in the variations of what all the modules share
/// that the object keeps (`dock.modules.common.hover.color` under `dock.items`).
#[test]
fn the_funnel_lists_reach_the_model_and_every_summary_id_resolves() {
    let (_, registry) = compiled();
    let mut with_summary = 0;
    for node in registry.nodes() {
        with_summary += usize::from(!node.summary.is_empty());
        let lists = std::iter::once(("summary".to_owned(), &node.summary)).chain(
            node.states
                .iter()
                .map(|state| (format!("state {}", state.id), &state.summary)),
        );
        for (what, ids) in lists {
            assert!(ids.len() <= 8, "{} {what}: more than 8 rows", node.id);
            for id in ids {
                let param = registry
                    .param(id)
                    .unwrap_or_else(|| panic!("{} {what}: unknown param {id}", node.id));
                assert_eq!(param.document, "theme", "{} {what}: {id}", node.id);
                assert_eq!(param.level, "simple", "{} {what}: {id}", node.id);
                let object = node.id.split('.').next().unwrap_or_default();
                assert!(
                    id.starts_with(&format!("{}.", node.id))
                        || id.starts_with("palette.")
                        || id.starts_with(&format!("{object}.modules.common.")),
                    "{} {what}: {id} is outside the node",
                    node.id
                );
            }
        }
    }
    assert!(
        with_summary > 30,
        "only {with_summary} nodes have a summary"
    );

    // The Dock shows seven rows, the Attention state of its items one.
    assert_eq!(registry.node("dock").unwrap().summary.len(), 7);
    let items = registry.node("dock.items").unwrap();
    assert_eq!(items.states.len(), 1);
    assert_eq!(items.states[0].id, "attention");
    assert_eq!(items.states[0].summary, ["palette.primary.200"]);
    assert_eq!(
        items.states[0].phrase,
        "In Attention, the icon calls in the Attention color, unless the Dock app response Effect sets its own"
    );

    // Search terms, on a node (the Dock's radius is a block of corners) and on a param.
    let radius = registry.node("dock.frame.radius").unwrap();
    assert!(radius.search_terms.iter().any(|term| term == "corners"));
    let opacity = registry.param("surfaces.common.background.color");
    assert!(
        opacity
            .unwrap()
            .search_terms
            .iter()
            .any(|term| term == "transparency")
    );
    assert!(
        registry
            .node("dock")
            .unwrap()
            .search_terms
            .iter()
            .any(|term| term == "taskbar")
    );
}

/// The five labels, keys unchanged.
#[test]
fn the_popups_vocabulary_reaches_the_model() {
    let (_, registry) = compiled();
    let node = |id: &str| registry.node(id).unwrap().label.as_str();
    assert_eq!(node("bar"), "Bar");
    assert_eq!(node("surfaces"), "Popups");
    assert_eq!(node("surfaces.common"), "All popups");
    assert_eq!(node("effects.surface-motion"), "Popup motion");
    let root = |id: &str| {
        registry
            .roots()
            .iter()
            .find(|root| root.id == id)
            .unwrap()
            .label
            .as_str()
    };
    assert_eq!(root("shell"), "Shared background");
    assert_eq!(root("surfaces"), "Popups");
}
