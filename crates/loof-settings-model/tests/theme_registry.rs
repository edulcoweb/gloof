//! What the compiled registry guarantees to the Look face of Carve: every simple Theme parameter has
//! a control that is drawn, and a colour names the foundation colour it is set to or inherits.

use loof_settings_model::Registry;
use loof_settings_model::engine::{Values, WidgetSpec, widget_for};
use loof_settings_model::theme_editor::hierarchy::foundation_reference;

fn registry() -> Registry {
    Registry::from_value(&loof_registry::Registry.to_json()).expect("the compiled registry")
}

fn pairs(values: &[(&str, &str)]) -> Values {
    values
        .iter()
        .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn every_simple_theme_parameter_has_a_widget_the_editor_draws_and_every_custom_widget_is_ported() {
    let registry = registry();
    let carriers: Vec<&str> = registry
        .macros()
        .iter()
        .filter(|macro_| macro_.kind == "preset")
        .map(|macro_| macro_.param.as_str())
        .collect();
    assert!(!carriers.is_empty());
    let mut checked = 0;
    for param in registry.params() {
        if param.document != "theme"
            || param.level != "simple"
            || carriers.contains(&param.id.as_str())
        {
            continue;
        }
        let widget = widget_for(param).unwrap_or_else(|error| panic!("{}: {error}", param.id));
        assert!(
            matches!(
                widget,
                WidgetSpec::Switch
                    | WidgetSpec::Color
                    | WidgetSpec::Slider { .. }
                    | WidgetSpec::Cards { .. }
                    | WidgetSpec::Select { .. }
                    | WidgetSpec::Set { .. }
                    | WidgetSpec::Grid { .. }
                    | WidgetSpec::Text
            ),
            "{} needs a list editor: {widget:?}",
            param.id
        );
        checked += 1;
    }
    assert!(checked > 100, "{checked} parameters");
    // The only `custom:` Theme parameters are the two grids that the editor carries.
    for param in registry.params() {
        if param.document != "theme" {
            continue;
        }
        if let Some(widget) = param.widget.as_deref().filter(|w| w.starts_with("custom:")) {
            assert!(
                matches!(widget, "custom:material-grid" | "custom:glass-preset-grid"),
                "{}: {widget} is not ported",
                param.id
            );
        }
    }
}

#[test]
fn a_colour_names_the_foundation_colour_it_is_set_to_or_inherits() {
    let registry = registry();
    let id = "dock.frame.border.color";
    let reference = |values: &Values, id: &str| foundation_reference(&registry, values, id);
    // Inherited: the registry default is `{palette.primary.500}` at the alpha of
    // `material.border.opacity` ("token · alpha" form): the token stays named.
    assert_eq!(
        reference(&Values::new(), id).as_deref(),
        Some("palette.primary.500")
    );
    // Another Theme color written in the document.
    let set = pairs(&[(id, "{palette.primary.400}")]);
    assert_eq!(reference(&set, id).as_deref(), Some("palette.primary.400"));
    // A token written with its alpha still points to the token.
    let faded = pairs(&[(
        id,
        "color-mix(in srgb, {palette.primary.400} 40%, transparent)",
    )]);
    assert_eq!(
        reference(&faded, id).as_deref(),
        Some("palette.primary.400")
    );
    // A free color, even equal to a token, points to nothing.
    let free = pairs(&[(id, "#b853ca")]);
    assert_eq!(reference(&free, id), None);
    // A setting that is not a color never has one.
    assert_eq!(reference(&free, "dock.frame.radius.top-left"), None);
}

#[test]
fn the_icon_pack_is_a_foundation_choice_that_nine_module_params_inherit() {
    // `icons.pack` (gloof, Lucide, Fluent, Phosphor; gloof by default) is read through the
    // `modules.<type>.icon.pack` of the modules that have glyphs, each of which follows it,
    // Media and Weather included.
    let registry = registry();
    let foundation = registry
        .params()
        .iter()
        .find(|param| param.id == "icons.pack")
        .expect("the foundation");
    assert_eq!(foundation.default, "gloof");
    let WidgetSpec::Select { options } = widget_for(foundation).expect("a widget") else {
        panic!("a list of packs");
    };
    let values: Vec<&str> = options.iter().map(|o| o.value.as_str()).collect();
    assert_eq!(values, ["gloof", "lucide", "fluent", "phosphor"]);
    // The six modules with glyphs, Media and Weather and the System menu, whose button
    // and actions draw from it.
    let modules = [
        "cpu",
        "ram",
        "disk",
        "net",
        "vol",
        "notifications",
        "media",
        "weather",
        "system-menu",
    ];
    let heirs = loof_registry::Registry.heirs("icons.pack");
    assert_eq!(heirs.len(), modules.len(), "{heirs:?}");
    let pack_of = |values: &Values, module: &str| {
        loof_settings_model::engine::resolve(
            &registry,
            values,
            &format!("modules.{module}.icon.pack"),
        )
        .expect("resolves")
        .value
    };
    let lucide = pairs(&[("icons.pack", "lucide")]);
    let net = pairs(&[
        ("icons.pack", "lucide"),
        ("modules.net.icon.pack", "phosphor"),
    ]);
    for module in modules {
        assert_eq!(pack_of(&Values::new(), module), "gloof", "{module}");
        assert_eq!(pack_of(&lucide, module), "lucide", "{module}");
    }
    assert_eq!(pack_of(&net, "net"), "phosphor");
    assert_eq!(pack_of(&net, "vol"), "lucide");
}
