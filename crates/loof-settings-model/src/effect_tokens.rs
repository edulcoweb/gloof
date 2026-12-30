//! Binding an Effect parameter to a token of the active Theme,
//! without GPUI.
//!
//! An Effect parameter has two sources: a **free value** (Custom) or a **Theme token** that it
//! follows. The core only accepts a reference to a registry parameter declared `reference = true`
//! and of the same Effect `kind` (`theme_token_registry` and `validate_parameter` of
//! `loof-core/src/effects.rs`); the registry received by Settings carries these two fields
//! (`reference`, `effect_kind` of [`crate::registry::Param`]), so the list of compatible tokens is
//! computed here, as the old Settings computes it in `effectThemeTokenEntries`.
//!
//! | here                                       | JS                                  |
//! | ------------------------------------------ | ----------------------------------- |
//! | [`theme_tokens`]                           | `effectThemeTokenEntries` (without parameter filter), `effectThemeColorEntries` |
//! | [`ParamSpec::accepts_token`]               | the filter of `effectThemeTokenEntries(spec)` |
//! | [`SettingsModel::effect_token_choices`]    | `effectThemeTokenEntries(spec)` with resolved values |
//! | [`custom_value_from_token`]                | `effectThemeCustomValue`            |
//! | [`SettingsModel::set_effect_param_source`] | the "Custom" choice of the selector, `bindAppearanceColorPickers` |
//! | [`SettingsModel::bind_effect_param_token`] | the choice of a token               |
//! | [`crate::effects::parameter_issue_in`]     | `effectParameterIssue` ("incompatible Theme token") |
//!
//! Written format: always `{ "theme": "--token" }`, which the core reads as a reference (the old
//! Settings writes nothing else). The `var(--token, fallback)` form is still read
//! (`theme_token_of`, manifest defaults) but is never produced here.
//!
//! Deliberate differences from the JS:
//!
//! - the token must also have an Effect `kind` that the core accepts for the Theme
//!   ([`ParamKind::supports_theme`]): the JS would have offered a free `number` or `length` token
//!   that the core rejects;
//! - the token name is the first alias as the registry declares it, like the core's table (the JS
//!   unqualifies it, which amounts to the same for the `--name` aliases of reference tokens);
//! - when leaving a token, the free value is the token's value **normalized** for the parameter
//!   (bounded, aligned to the step, `px` added) instead of the raw Theme string.

use serde_json::{Value, json};

use crate::drafts::EffectsDraft;
use crate::effects::{ParamKind, ParamSpec, parse_px, theme_token_of};
use crate::engine::{Values, resolve};
use crate::registry::{Param, Registry};
use crate::state::SettingsModel;

/// A Theme parameter that an Effect parameter can reference (`reference = true`).
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeToken {
    /// The canonical identifier in the registry (`palette.primary.200`).
    pub id: String,
    /// The CSS name the core expects in `{ "theme": … }` (`--primary-200`): the first alias.
    pub name: String,
    pub label: String,
    /// The Effect `kind` the token feeds.
    pub kind: ParamKind,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// The registry default, fallback value when the Theme says nothing about it.
    pub default: String,
}

impl ThemeToken {
    /// The token of a registry parameter, or `None` if it is not referenceable (not
    /// `reference`, not a Theme one, no alias, or a `kind` the core does not accept).
    pub fn from_param(param: &Param) -> Option<Self> {
        if !param.reference || param.document != "theme" {
            return None;
        }
        let kind = param
            .effect_kind
            .as_deref()
            .and_then(ParamKind::from_wire)
            .or_else(|| (param.kind == "color").then_some(ParamKind::Color))
            .filter(|kind| kind.supports_theme())?;
        let name = param.aliases.first()?.clone();
        let label = if param.label.is_empty() {
            name.trim_start_matches('-').replace('-', " ")
        } else {
            param.label.clone()
        };
        Some(Self {
            id: param.id.clone(),
            name,
            label,
            kind,
            min: param.min,
            max: param.max,
            default: param.default.clone(),
        })
    }

    /// The token value in the (composed) values of a Theme: inheritance resolved, otherwise the
    /// default.
    pub fn resolved(&self, registry: &Registry, values: &Values) -> String {
        resolve(registry, values, &self.id)
            .map(|resolved| resolved.value)
            .unwrap_or_else(|_| self.default.clone())
    }
}

/// All the referenceable tokens of the registry, in its order.
pub fn theme_tokens(registry: &Registry) -> Vec<ThemeToken> {
    registry
        .params()
        .iter()
        .filter_map(ThemeToken::from_param)
        .collect()
}

/// The tokens to set in the Effects draft: `None` when the registry is empty (no
/// snapshot: local validation lets the core decide rather than rejecting everything).
pub fn theme_tokens_of_registry(registry: &Registry) -> Option<Vec<ThemeToken>> {
    (!registry.params().is_empty()).then(|| theme_tokens(registry))
}

impl ParamSpec {
    /// This parameter can reference a Theme token (its `kind` allows it).
    pub fn supports_theme(&self) -> bool {
        self.kind.supports_theme()
    }

    /// This token fits this parameter: same `kind`, and bounds that fit within those of the
    /// parameter (`validate_parameter` of the core: a token wider than the parameter is rejected).
    pub fn accepts_token(&self, token: &ThemeToken) -> bool {
        self.supports_theme()
            && token.kind == self.kind
            && self
                .min
                .is_none_or(|min| token.min.is_none_or(|token_min| token_min >= min))
            && self
                .max
                .is_none_or(|max| token.max.is_none_or(|token_max| token_max <= max))
    }
}

/// A token offered to a parameter, with its value in the active Theme.
#[derive(Clone, Debug, PartialEq)]
pub struct TokenChoice {
    pub token: ThemeToken,
    /// The value resolved in the composed values of the active Theme (`#dab9df`, `11px`, `0.66`).
    pub value: String,
}

/// Where a parameter takes its value from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamSource {
    /// A free value (Custom value).
    Custom,
    /// A token of the active Theme: the value follows the Theme.
    ThemeToken,
}

/// The free value a parameter keeps when it is detached from a token: the token's value, put in
/// the parameter's form. Without a value (token not found), a neutral default.
pub fn custom_value_from_token(spec: &ParamSpec, resolved: Option<&str>) -> Value {
    let text = resolved.map(str::trim).filter(|text| !text.is_empty());
    match spec.kind {
        ParamKind::Color => Value::String(text.unwrap_or("#000000").to_owned()),
        ParamKind::Boolean | ParamKind::Choice => spec.default.clone(),
        kind => {
            let number = text.and_then(|text| {
                if kind.is_length() {
                    parse_px(text).or_else(|| text.parse::<f64>().ok())
                } else {
                    text.parse::<f64>().ok()
                }
            });
            spec.write_number(number.unwrap_or_else(|| spec.min.unwrap_or(0.)))
        }
    }
}

/// The value follows the Theme: it references a token the parameter can follow (`choices`), or it
/// is an explicit `{ "theme": … }` reference, even to an incompatible token (it is an error to
/// fix, not a free value). A `var(--variable, fallback)` text to something other than a compatible
/// token is a free value: it is the default of several shipped Effects.
pub fn is_theme_bound(value: &Value, choices: &[TokenChoice]) -> bool {
    match theme_token_of(value) {
        Some(token) => value.is_object() || choices.iter().any(|choice| choice.token.name == token),
        None => false,
    }
}

/// The Theme reference as the core reads it: `{ "theme": "--token" }`.
pub fn theme_reference(token: &str) -> Value {
    json!({ "theme": token })
}

impl EffectsDraft {
    /// Why the value does not fit the parameter, Theme tokens included
    /// ([`crate::effects::parameter_issue_in`] with the draft tokens).
    pub fn parameter_issue(&self, name: &str, value: &Value, spec: &ParamSpec) -> Option<String> {
        crate::effects::parameter_issue_in(name, value, Some(spec), self.theme_tokens())
    }
}

impl SettingsModel {
    /// The values of the active Theme: the composition (`composed_values` of the library),
    /// otherwise the values of the active base Theme (`themeLibrary?.composed_values ||
    /// activeTheme()?.values`).
    pub fn active_theme_values(&self) -> Values {
        self.library()
            .and_then(|library| {
                library
                    .composed_values
                    .clone()
                    .or_else(|| library.active_base().map(|theme| theme.values.clone()))
            })
            .unwrap_or_default()
    }

    /// The tokens of the active Theme that a parameter can reference, in registry order, with their
    /// resolved value (`effectThemeTokenEntries`). Empty for a parameter that accepts none.
    pub fn effect_token_choices(&self, spec: &ParamSpec) -> Vec<TokenChoice> {
        if !spec.supports_theme() {
            return Vec::new();
        }
        let values = self.active_theme_values();
        theme_tokens(self.registry())
            .into_iter()
            .filter(|token| spec.accepts_token(token))
            .map(|token| TokenChoice {
                value: token.resolved(self.registry(), &values),
                token,
            })
            .collect()
    }

    /// The value written for a parameter at a level (common or surface), otherwise inherited from
    /// the common level, otherwise the manifest default.
    fn effect_param_value(
        &self,
        effect_id: &str,
        surface: Option<&str>,
        spec: &ParamSpec,
    ) -> Value {
        self.effects()
            .assignment(effect_id)
            .map_or_else(|| spec.default.clone(), |a| a.value_of(surface, spec))
    }

    /// Binds a parameter to the active Theme's `token`: writes `{ "theme": "--token" }`. Rejected
    /// (`false`, nothing written) if the Effect or the parameter is unknown or if the token does
    /// not fit (`kind`, bounds): the interface only offers compatible tokens.
    pub fn bind_effect_param_token(
        &mut self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
        token: &str,
    ) -> bool {
        let catalog = self.effects_catalog();
        let Some(spec) = catalog
            .effect(effect_id)
            .and_then(|effect| effect.param(name))
        else {
            return false;
        };
        if !self
            .effect_token_choices(spec)
            .iter()
            .any(|choice| choice.token.name == token)
        {
            return false;
        }
        self.effects_mut()
            .set_parameter(effect_id, surface, name, theme_reference(token))
    }

    /// The choice of a token in a parameter's color picker (a Theme swatch that carries a
    /// reference): binds the parameter to the token like [`Self::bind_effect_param_token`]. At the
    /// common level, when the manifest default already follows this token (`var(--primary-200,
    /// …)`), the written value is removed: the row goes back to its default instead of writing an
    /// equivalent reference. Same rejections as [`Self::bind_effect_param_token`].
    pub fn pick_effect_param_token(
        &mut self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
        token: &str,
    ) -> bool {
        let catalog = self.effects_catalog();
        let Some(spec) = catalog
            .effect(effect_id)
            .and_then(|effect| effect.param(name))
        else {
            return false;
        };
        let follows_by_default = surface.is_none()
            && theme_token_of(&spec.default).as_deref() == Some(token)
            && self
                .effect_token_choices(spec)
                .iter()
                .any(|choice| choice.token.name == token);
        if follows_by_default {
            return self.effects_mut().clear_parameter(effect_id, None, name);
        }
        self.bind_effect_param_token(effect_id, surface, name, token)
    }

    /// Chooses "Custom value" or "Theme token" for a parameter.
    ///
    /// - `Custom` from a token: the free value starts from the token's value in the active Theme
    ///   (`effectThemeCustomValue`). Already free: nothing changes.
    /// - `ThemeToken` from a free value: goes back to "Follows the Theme" when the manifest default
    ///   is a compatible token (at the common level, the written value is removed; on a surface,
    ///   the token is written so as not to fall back to a free common value), otherwise binds the
    ///   first compatible token. Already bound: nothing changes.
    ///
    /// `false` if the Effect or the parameter is unknown, or if no compatible token exists.
    pub fn set_effect_param_source(
        &mut self,
        effect_id: &str,
        surface: Option<&str>,
        name: &str,
        source: ParamSource,
    ) -> bool {
        let catalog = self.effects_catalog();
        let Some(spec) = catalog
            .effect(effect_id)
            .and_then(|effect| effect.param(name))
        else {
            return false;
        };
        let current = self.effect_param_value(effect_id, surface, spec);
        let choices = self.effect_token_choices(spec);
        let bound = is_theme_bound(&current, &choices);
        match (source, bound) {
            (ParamSource::Custom, false) | (ParamSource::ThemeToken, true) => true,
            (ParamSource::Custom, true) => {
                let resolved = theme_token_of(&current).and_then(|token| {
                    choices
                        .iter()
                        .find(|choice| choice.token.name == token)
                        .map(|choice| choice.value.as_str())
                });
                let value = custom_value_from_token(spec, resolved);
                self.effects_mut()
                    .set_parameter(effect_id, surface, name, value)
            }
            (ParamSource::ThemeToken, false) => {
                let default_token = theme_token_of(&spec.default)
                    .filter(|token| choices.iter().any(|choice| &choice.token.name == token));
                match (default_token, surface) {
                    (Some(_), None) => self.effects_mut().clear_parameter(effect_id, None, name),
                    (Some(token), Some(_)) => {
                        self.bind_effect_param_token(effect_id, surface, name, &token)
                    }
                    (None, _) => match choices.first() {
                        Some(first) => {
                            let token = first.token.name.clone();
                            self.bind_effect_param_token(effect_id, surface, name, &token)
                        }
                        None => false,
                    },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn param(id: &str, kind: &str, effect_kind: Option<&str>, alias: &str) -> Value {
        let mut value = json!({
            "id": id, "document": "theme", "kind": kind, "reference": true, "label": id,
            "aliases": [alias], "default": "0"
        });
        if let Some(effect_kind) = effect_kind {
            value["effect_kind"] = json!(effect_kind);
        }
        value
    }

    /// The minimal registry of `settings.test.js` ("semantic Effect kinds only expose matching
    /// Theme foundations"), plus two colors.
    fn registry() -> Registry {
        let mut radius = param("shape.radius", "length", Some("radius"), "--radius");
        radius["min"] = json!(0.);
        radius["max"] = json!(32.);
        radius["default"] = json!("8px");
        let mut blur = param("material.blur", "length", Some("blur"), "--blur");
        blur["min"] = json!(0.);
        blur["max"] = json!(48.);
        blur["default"] = json!("14px");
        let mut opacity = param(
            "material.opacity",
            "number",
            Some("material_opacity"),
            "--material-opacity",
        );
        opacity["min"] = json!(0.35);
        opacity["max"] = json!(1.);
        opacity["default"] = json!("0.72");
        let mut hidden = param("palette.hidden", "color", None, "--hidden");
        hidden["reference"] = json!(false);
        let mut labelled = param("palette.primary.200", "color", None, "--primary-200");
        labelled["label"] = json!("Primary 200");
        labelled["default"] = json!("#dab9df");
        let danger = param("palette.feedback.danger", "color", None, "--danger");
        let mut free = param("misc.free-number", "number", Some("number"), "--free");
        free["default"] = json!("3");
        let no_alias = json!({
            "id": "shape.radius-sm", "document": "theme", "kind": "length", "reference": true,
            "effect_kind": "radius"
        });
        let config = json!({
            "id": "dock.size", "document": "config", "kind": "length", "reference": true,
            "effect_kind": "radius", "aliases": ["--dock-size"]
        });
        Registry::from_value(&json!({
            "params": [radius, blur, opacity, hidden, labelled, danger, free, no_alias, config]
        }))
        .unwrap()
    }

    fn spec(kind: ParamKind, min: Option<f64>, max: Option<f64>, default: Value) -> ParamSpec {
        ParamSpec {
            name: "p".into(),
            kind,
            default,
            min,
            max,
            step: None,
            label: "P".into(),
            description: None,
            registry_id: None,
            percent: false,
            choices: Vec::new(),
        }
    }

    fn names(tokens: &[&ThemeToken]) -> Vec<String> {
        tokens.iter().map(|token| token.name.clone()).collect()
    }

    fn compatible(registry: &Registry, spec: &ParamSpec) -> Vec<String> {
        let tokens = theme_tokens(registry);
        names(
            &tokens
                .iter()
                .filter(|token| spec.accepts_token(token))
                .collect::<Vec<_>>(),
        )
    }

    // `settings.test.js` 1956: only the tokens of the right `effect_kind` are offered.
    #[test]
    fn only_tokens_of_the_matching_effect_kind_are_offered() {
        let registry = registry();
        assert_eq!(
            compatible(
                &registry,
                &spec(ParamKind::Radius, None, None, json!("8px"))
            ),
            ["--radius"]
        );
        assert_eq!(
            compatible(&registry, &spec(ParamKind::Blur, None, None, json!("8px"))),
            ["--blur"]
        );
        assert_eq!(
            compatible(
                &registry,
                &spec(ParamKind::MaterialOpacity, None, None, json!(0.5))
            ),
            ["--material-opacity"]
        );
        assert_eq!(
            compatible(
                &registry,
                &spec(ParamKind::Color, None, None, json!("#fff"))
            ),
            ["--primary-200", "--danger"]
        );
        // Neither a boolean nor a free quantity has a token: the core rejects `Number` and
        // `Length`.
        assert!(
            compatible(
                &registry,
                &spec(ParamKind::Boolean, None, None, json!(true))
            )
            .is_empty()
        );
        assert!(compatible(&registry, &spec(ParamKind::Number, None, None, json!(1))).is_empty());
        assert!(
            compatible(
                &registry,
                &spec(ParamKind::Length, None, None, json!("1px"))
            )
            .is_empty()
        );
    }

    #[test]
    fn a_token_must_fit_inside_the_bounds_of_the_parameter() {
        let registry = registry();
        // `--radius` goes from 0 to 32: a 0–48 parameter accepts it, a 0–16 parameter does not.
        let wide = spec(ParamKind::Radius, Some(0.), Some(48.), json!("8px"));
        let narrow = spec(ParamKind::Radius, Some(0.), Some(16.), json!("8px"));
        let high_floor = spec(ParamKind::Radius, Some(4.), Some(48.), json!("8px"));
        assert_eq!(compatible(&registry, &wide), ["--radius"]);
        assert!(compatible(&registry, &narrow).is_empty());
        assert!(compatible(&registry, &high_floor).is_empty());
    }

    #[test]
    fn only_declared_theme_references_with_an_alias_are_tokens() {
        let tokens = theme_tokens(&registry());
        let all: Vec<_> = tokens.iter().map(|token| token.name.as_str()).collect();
        // Neither `reference = false`, nor without an alias, nor a configuration parameter, nor
        // `number`.
        assert_eq!(
            all,
            [
                "--radius",
                "--blur",
                "--material-opacity",
                "--primary-200",
                "--danger"
            ]
        );
        assert_eq!(tokens[3].label, "Primary 200");
        assert_eq!(tokens[3].kind, ParamKind::Color);
        // A token without a label derives one from the CSS name.
        let anonymous = ThemeToken::from_param(&Param {
            id: "x.y".into(),
            document: "theme".into(),
            kind: "color".into(),
            reference: true,
            aliases: vec!["--x-y".into()],
            ..Param::default()
        })
        .unwrap();
        assert_eq!(anonymous.label, "x y");
    }

    // `settings.test.js` 1956: « incompatible Theme token ».
    #[test]
    fn an_incompatible_token_is_a_local_issue_and_a_compatible_one_is_not() {
        let registry = registry();
        let tokens = theme_tokens(&registry);
        let radius = spec(ParamKind::Radius, Some(0.), Some(48.), json!("8px"));
        let issue = |value: Value| {
            crate::effects::parameter_issue_in("radius", &value, Some(&radius), Some(&tokens))
        };
        assert_eq!(issue(json!({ "theme": "--radius" })), None);
        assert_eq!(
            issue(json!({ "theme": "--blur" })).as_deref(),
            Some("radius references an incompatible Theme token.")
        );
        assert_eq!(
            issue(json!({ "theme": "--unknown" })).as_deref(),
            Some("radius references an incompatible Theme token.")
        );
        // `var(--variable, fallback)` is free CSS for the core: not checked.
        assert_eq!(issue(json!("var(--radius, 8px)")), None);
        assert_eq!(issue(json!("var(--blur, 8px)")), None);
        // Without a token list, the core decides.
        assert_eq!(
            crate::effects::parameter_issue_in(
                "radius",
                &json!({ "theme": "--blur" }),
                Some(&radius),
                None
            ),
            None
        );
    }

    #[test]
    fn leaving_a_token_keeps_its_value_in_the_shape_of_the_parameter() {
        let opacity = ParamSpec {
            step: Some(0.01),
            ..spec(
                ParamKind::MaterialOpacity,
                Some(0.35),
                Some(1.),
                json!(0.72),
            )
        };
        // `settings.test.js` 1956: `effectThemeCustomValue` of an opacity at 0.66 → .66.
        assert_eq!(custom_value_from_token(&opacity, Some("0.66")), json!(0.66));
        let radius = ParamSpec {
            step: Some(1.),
            ..spec(ParamKind::Radius, Some(0.), Some(48.), json!("8px"))
        };
        assert_eq!(
            custom_value_from_token(&radius, Some("11px")),
            json!("11px")
        );
        // Off the step: aligned; unreadable: the minimum.
        assert_eq!(
            custom_value_from_token(&radius, Some("11.4px")),
            json!("11px")
        );
        assert_eq!(
            custom_value_from_token(&radius, Some("calc(1px)")),
            json!("0px")
        );
        let color = spec(ParamKind::Color, None, None, json!("#fff"));
        assert_eq!(
            custom_value_from_token(&color, Some("#112233")),
            json!("#112233")
        );
        assert_eq!(custom_value_from_token(&color, None), json!("#000000"));
    }

    fn model(assignment_parameters: Value) -> SettingsModel {
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&crate::state::Snapshot {
                revision: "r".into(),
                config: json!({}),
                registry: json!({ "params": registry_params() }),
                appearance: json!({
                    "available": true,
                    "library": {
                        "active_theme": "active",
                        "themes": [{ "id": "active", "name": "Active", "values": {} }],
                        "composed_values": {
                            "shape.radius": "11px",
                            "material.opacity": "0.66",
                            "palette.primary.200": "#112233"
                        }
                    }
                }),
                effects: json!({
                    "available": true,
                    "revision": "sha256:e",
                    "surfaces": [{ "id": "dock-main", "kind": "dock" }],
                    "effects": [{
                        "id": "material", "name": "Material", "version": "1.0.0",
                        "targets": ["dock"], "zones": ["surface.material"],
                        "parameters": {
                            "opacity": { "kind": "material_opacity", "default": 0.72, "min": 0.35, "max": 1.0, "step": 0.01 },
                            "radius": { "kind": "radius", "default": { "theme": "--radius" }, "min": 0.0, "max": 48.0, "step": 1.0 },
                            "glow": { "kind": "color", "default": "#ff00aa" },
                            "ghost": { "kind": "color", "default": "var(--chip, #101010)" },
                            "halo": { "kind": "color", "default": "var(--primary-200, #dab9df)" },
                            "scale": { "kind": "number", "default": 1.0, "min": 0.0, "max": 2.0, "step": 0.1 }
                        }
                    }],
                    "assignments": [{
                        "effect": "material", "enabled": true, "scope": { "kind": "all_docks" },
                        "parameters": assignment_parameters
                    }]
                }),
            })
            .unwrap();
        model
    }

    fn registry_params() -> Value {
        json!(
            [
                { "id": "shape.radius", "document": "theme", "kind": "length", "reference": true,
                  "effect_kind": "radius", "min": 0.0, "max": 32.0, "aliases": ["--radius"], "default": "8px" },
                { "id": "material.opacity", "document": "theme", "kind": "number", "reference": true,
                  "effect_kind": "material_opacity", "min": 0.35, "max": 1.0, "aliases": ["--material-opacity"], "default": "0.72" },
                { "id": "palette.primary.200", "document": "theme", "kind": "color", "reference": true,
                  "aliases": ["--primary-200"], "default": "#dab9df" },
                { "id": "palette.feedback.danger", "document": "theme", "kind": "color", "reference": true,
                  "aliases": ["--danger"], "default": "#cc3344" }
            ]
        )
    }

    fn written(model: &SettingsModel, name: &str) -> Option<Value> {
        model
            .effects()
            .assignment("material")
            .and_then(|assignment| assignment.parameters.get(name).cloned())
    }

    // A Theme swatch chosen in the picker: the reference to the token, never the copied color;
    // the token that the default already follows restores the default at the common level.
    #[test]
    fn picking_a_theme_swatch_writes_the_token_reference() {
        let mut model = model(json!({ "halo": "#445566" }));
        assert!(model.pick_effect_param_token("material", None, "glow", "--danger"));
        assert_eq!(
            written(&model, "glow"),
            Some(json!({ "theme": "--danger" }))
        );
        assert!(model.pick_effect_param_token("material", None, "halo", "--primary-200"));
        assert_eq!(
            written(&model, "halo"),
            None,
            "back to the default it follows"
        );
        assert!(model.pick_effect_param_token(
            "material",
            Some("dock-main"),
            "halo",
            "--primary-200"
        ));
        assert_eq!(
            model.effects().assignment("material").unwrap().overrides["dock-main"].parameters["halo"],
            json!({ "theme": "--primary-200" }),
            "a surface writes the token, not to fall back on a free common value"
        );
        assert!(!model.pick_effect_param_token("material", None, "glow", "--radius"));
        assert!(!model.pick_effect_param_token("material", None, "nothing", "--danger"));
        assert_eq!(
            written(&model, "glow"),
            Some(json!({ "theme": "--danger" }))
        );
    }

    // `settings.test.js` 1890: an already-bound color parameter keeps its reference, whose value
    // is that of the active Theme; another token is chosen from the list.
    #[test]
    fn a_color_can_follow_any_palette_token_and_leave_it() {
        let mut model = model(json!({ "glow": { "theme": "--primary-200" } }));
        let catalog = model.effects_catalog();
        let glow = catalog.effect("material").unwrap().param("glow").unwrap();
        let choices = model.effect_token_choices(glow);
        let offered: Vec<_> = choices
            .iter()
            .map(|choice| (choice.token.name.as_str(), choice.value.as_str()))
            .collect();
        assert_eq!(
            offered,
            [("--primary-200", "#112233"), ("--danger", "#cc3344")]
        );
        assert!(model.effects().issues().messages().is_empty());

        assert!(model.bind_effect_param_token("material", None, "glow", "--danger"));
        assert_eq!(
            written(&model, "glow"),
            Some(json!({ "theme": "--danger" }))
        );

        // Leaving the token: the free value starts from the token's value in the active Theme.
        assert!(model.set_effect_param_source("material", None, "glow", ParamSource::Custom));
        assert_eq!(written(&model, "glow"), Some(json!("#cc3344")));
        assert!(model.effects().issues().messages().is_empty());
        // Already free: nothing moves; one can go back to a token.
        assert!(model.set_effect_param_source("material", None, "glow", ParamSource::Custom));
        assert_eq!(written(&model, "glow"), Some(json!("#cc3344")));
        assert!(model.set_effect_param_source("material", None, "glow", ParamSource::ThemeToken));
        assert_eq!(
            written(&model, "glow"),
            Some(json!({ "theme": "--primary-200" }))
        );
    }

    #[test]
    fn a_number_follows_a_compatible_token_and_the_unbounded_one_cannot() {
        let mut model = model(json!({ "opacity": 0.5 }));
        // An incompatible token is rejected and writes nothing.
        assert!(!model.bind_effect_param_token("material", None, "opacity", "--radius"));
        assert_eq!(written(&model, "opacity"), Some(json!(0.5)));
        // A free `number` has no token: no "Theme token" choice.
        assert!(!model.set_effect_param_source("material", None, "scale", ParamSource::ThemeToken));
        assert!(!model.bind_effect_param_token("material", None, "scale", "--radius"));

        assert!(model.set_effect_param_source(
            "material",
            None,
            "opacity",
            ParamSource::ThemeToken
        ));
        assert_eq!(
            written(&model, "opacity"),
            Some(json!({ "theme": "--material-opacity" }))
        );
        assert!(model.set_effect_param_source("material", None, "opacity", ParamSource::Custom));
        assert_eq!(written(&model, "opacity"), Some(json!(0.66)));
    }

    // Going back to "Follows the Theme": the manifest default is the token, the written value
    // drops.
    #[test]
    fn going_back_to_the_theme_clears_the_value_when_the_default_is_a_token() {
        let mut model = model(json!({ "radius": "20px" }));
        assert_eq!(
            model.effects().draft().assignments,
            model.effects().baseline().assignments,
            "nothing is written yet"
        );
        assert!(model.set_effect_param_source("material", None, "radius", ParamSource::ThemeToken));
        assert_eq!(written(&model, "radius"), None);
        // On a surface, the token is written: the free common value must not take its place.
        assert!(
            model
                .effects_mut()
                .set_override("material", "dock-main", true)
        );
        assert!(model.effects_mut().set_parameter(
            "material",
            Some("dock-main"),
            "radius",
            json!("5px")
        ));
        assert!(model.set_effect_param_source(
            "material",
            Some("dock-main"),
            "radius",
            ParamSource::ThemeToken
        ));
        let value = model.effects().assignment("material").unwrap().overrides["dock-main"]
            .parameters["radius"]
            .clone();
        assert_eq!(value, json!({ "theme": "--radius" }));
    }

    // The `var(--variable, fallback)` defaults of the shipped Effects: a compatible token is
    // followed, another variable is a free value (never an error on a value the user did not
    // write).
    #[test]
    fn a_css_default_follows_the_theme_only_when_it_names_a_compatible_token() {
        let mut model = model(json!({}));
        let catalog = model.effects_catalog();
        let effect = catalog.effect("material").unwrap();
        let (ghost, halo) = (
            effect.param("ghost").unwrap(),
            effect.param("halo").unwrap(),
        );
        let (ghost_choices, halo_choices) = (
            model.effect_token_choices(ghost),
            model.effect_token_choices(halo),
        );
        assert!(!is_theme_bound(&ghost.default, &ghost_choices));
        assert!(is_theme_bound(&halo.default, &halo_choices));
        assert!(model.effects().issues().messages().is_empty());

        // `halo` follows `--primary-200`: detaching it writes its color, going back removes the
        // value.
        assert!(model.set_effect_param_source("material", None, "halo", ParamSource::Custom));
        assert_eq!(written(&model, "halo"), Some(json!("#112233")));
        assert!(model.set_effect_param_source("material", None, "halo", ParamSource::ThemeToken));
        assert_eq!(written(&model, "halo"), None);
        // `ghost` is free: "Theme token" binds the first color token.
        assert!(model.set_effect_param_source("material", None, "ghost", ParamSource::ThemeToken));
        assert_eq!(
            written(&model, "ghost"),
            Some(json!({ "theme": "--primary-200" }))
        );
        // An explicit reference to an incompatible token stays "bound": it needs fixing.
        assert!(is_theme_bound(
            &json!({ "theme": "--radius" }),
            &ghost_choices
        ));
        assert!(!is_theme_bound(
            &json!("var(--radius, 8px)"),
            &ghost_choices
        ));
    }

    #[test]
    fn the_save_is_blocked_by_an_incompatible_token_and_unblocked_by_a_valid_one() {
        let mut model = model(json!({}));
        assert!(model.effects_mut().set_parameter(
            "material",
            None,
            "opacity",
            json!({ "theme": "--radius" })
        ));
        let issues = model.effects().issues();
        assert_eq!(
            issues
                .parameters
                .iter()
                .map(|issue| issue.message.as_str())
                .collect::<Vec<_>>(),
            ["opacity references an incompatible Theme token."]
        );
        assert_eq!(model.effects().local_issues().len(), 1);
        assert!(model.effects_preview_params().is_none());
        assert!(model.bind_effect_param_token("material", None, "opacity", "--material-opacity"));
        assert!(model.effects().local_issues().is_empty());
        assert!(model.effects_preview_params().is_some());
    }

    #[test]
    fn a_registry_without_parameters_leaves_the_core_to_judge() {
        assert_eq!(theme_tokens_of_registry(&Registry::default()), None);
        let draft = EffectsDraft::default();
        assert_eq!(draft.theme_tokens(), None);
    }
}
