//! Typed style of the GPUI surfaces (L3 registry): the registry and the composed Theme
//! (format 4, id-keyed) become layers ordered, resolved into typed
//! values. The shell reads no CSS file: the `Origin::Theme` layer comes directly from
//! `ThemeLibrary::composed_values()` (via `SettingsState`, in memory). The `Origin::Effect` layer
//! comes from [`crate::effects::EffectRuntime::effect_css`], a short `:root { --token: value }`
//! block that the core writes itself from the `[values]` of the active Effects, never from a file.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use loof_ipc::SurfaceId;
use loof_style::{Declaration, Layer, Origin, Style, Token, bar, css, dock, popup};

/// Registry slice to resolve for a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slice {
    Dock,
    Bar,
    /// Flyout, Panel and Overlay surfaces of the popups.
    Popup,
}

impl Slice {
    /// The type a layer can name (`dock`, `bar`); `None` for the popups, which are one
    /// surface for all of them and only take the layers that apply everywhere.
    fn target_type(self) -> Option<&'static str> {
        match self {
            Slice::Dock => Some("dock"),
            Slice::Bar => Some("bar"),
            Slice::Popup => None,
        }
    }

    /// Tokens of the slice, derived from the registry (`consumers`) — no longer
    /// a hand-written list.
    fn tokens(self) -> &'static [Token] {
        match self {
            Slice::Dock => dock::tokens(),
            Slice::Bar => bar::tokens(),
            Slice::Popup => popup::tokens(),
        }
    }

    /// Scope of the surface's element in the CSS text of an Effect (Effects only: the Theme layer
    /// has no file scope).
    fn element(self) -> &'static [&'static str] {
        match self {
            Slice::Dock => &[".dock-root", ".dock", ".dock-root, .dock"],
            Slice::Bar => &[".bar"],
            Slice::Popup => POPUP_ELEMENT,
        }
    }
}

/// The popup scene, then the rule specific to each surface (glass grain).
const POPUP_ELEMENT: &[&str] = &[
    ".popup-stage",
    popup::SURFACE_RULES[0],
    popup::SURFACE_RULES[1],
    popup::SURFACE_RULES[2],
];

/// Where the layers of a surface come from. `theme` is the current composed Theme (format 4,
/// id-keyed) — the saved value, or the Settings preview draft in progress, at the caller's choice
/// (`SettingsState` decides which one to expose). There is no longer a distinct "surface-specific"
/// file: the registry already carries `bar.*`/`dock.*` separately in the same flat map (the
/// "type base" becomes moot).
pub(crate) struct Sources<'a> {
    pub theme: Option<&'a BTreeMap<String, String>>,
    pub effects: Option<&'a crate::effects::EffectRuntime>,
}

/// Inherited scope then element scope, for the CSS text of an Effect only.
const INHERITED: &[&str] = &[":root", "html"];

fn effect_layer(slice: Slice, sources: &[&str]) -> Layer {
    let mut declarations = Vec::new();
    for roots in [INHERITED, slice.element()] {
        for source in sources {
            declarations.extend(css::extract(source, roots).declarations);
        }
    }
    Layer {
        origin: Origin::Effect,
        declarations,
    }
}

/// Resolution context for deciding whether one declaration is a genuine edit of a Theme — reused
/// across every candidate so the (fixed, registry-wide) token list and registry-origin layer are
/// each built once, not once per candidate. Its name is historical: it is live (the redundant-key
/// pruning of `crate::themes` and the Settings golden checks use it), not a legacy CSS path.
pub(crate) struct LegacyResolution {
    tokens: Vec<Token>,
    registry_layer: Layer,
}

impl LegacyResolution {
    /// Every registry param `loof-style` can represent as a typed `Value` (`derive::kind_of`) —
    /// not just one slice's `consumers`-derived subset: a candidate id may belong to no slice at
    /// all (an orphan, still a real editable Theme token), and a value referencing another token
    /// via `var()`/`calc()` needs that other token present to resolve, regardless of which slice
    /// either belongs to.
    pub(crate) fn new() -> Self {
        let tokens: Vec<Token> = loof_style::registry::Registry
            .params()
            .iter()
            .filter_map(|param| {
                let kind = loof_style::derive::kind_of(param)?;
                let name = crate::theme_keys::css_name_for_id(param.id).unwrap_or(param.id);
                Some(Token {
                    id: param.id,
                    name,
                    kind,
                })
            })
            .collect();
        let registry_layer = loof_style::derive::registry_layer(&tokens);
        Self {
            tokens,
            registry_layer,
        }
    }

    /// Resolves every representable id against `theme` (id-keyed, e.g. the active Theme's own
    /// composed values, or that same map with one candidate id overridden) — registry defaults
    /// then Theme, no Effect layer (only Theme-scope values are ever compared). Only the golden
    /// checks still resolve everything at once; `changes` resolves the one id it compares.
    #[cfg(test)]
    pub(crate) fn resolve(&self, theme: &BTreeMap<String, String>) -> Style {
        loof_style::resolve(
            &self.tokens,
            &[self.registry_layer.clone(), theme_layer(Some(theme))],
        )
    }

    /// What `resolve(theme).get(id)` would give, resolving that one id only: each token resolves
    /// from the layers alone, never from another token's result, so the rest of the registry
    /// (thousands of tokens) need not be evaluated. `None` when `id` isn't a representable registry
    /// param at all.
    fn resolve_id(
        &self,
        theme: &BTreeMap<String, String>,
        id: &str,
    ) -> Option<Option<loof_style::value::Value>> {
        let tokens: Vec<Token> = self
            .tokens
            .iter()
            .filter(|token| token.id == id)
            .copied()
            .collect();
        if tokens.is_empty() {
            return None;
        }
        let style = loof_style::resolve(
            &tokens,
            &[self.registry_layer.clone(), theme_layer(Some(theme))],
        );
        Some(style.get(id))
    }

    /// Whether declaring `id = raw` on top of `theme` resolves to a *different* typed `Value` than
    /// `theme` resolved alone — never a text comparison: a value that, once `var()`/`calc()` are
    /// evaluated, equals what the registry/Theme already produce is not a real edit. `None` when
    /// `id` isn't a representable registry param at all. Only `id` is resolved, twice: a whole
    /// resolution per candidate made a Theme save, and the golden test over every bundled Theme,
    /// quadratic in the registry size.
    pub(crate) fn changes(
        &self,
        theme: &BTreeMap<String, String>,
        id: &str,
        raw: &str,
    ) -> Option<bool> {
        let base = self.resolve_id(theme, id)?;
        let mut candidate = theme.clone();
        candidate.insert(id.to_owned(), raw.to_owned());
        Some(self.resolve_id(&candidate, id)? != base)
    }
}

fn text(value: &Option<String>) -> Vec<&str> {
    value.iter().map(String::as_str).collect()
}

/// `Origin::Theme` layer from the composed (id-keyed) Theme: each entry becomes a CSS-flavoured
/// declaration named by its primary CSS alias (`crate::theme_keys`), so that the `loof_style::eval`
/// evaluator (`var()`/`calc()` text, unchanged) resolves it as before. A key with no known alias
/// (an id with no declared CSS alias, or a name inherited from a migration unable to translate
/// it) keeps its own text as its name: `count_unknown_declarations` then logs it as a
/// local variable outside the registry, exactly like an old undeclared `--name`.
fn theme_layer(theme: Option<&BTreeMap<String, String>>) -> Layer {
    let declarations = theme
        .into_iter()
        .flatten()
        .map(|(id, value)| Declaration {
            name: crate::theme_keys::css_name_for_id(id)
                .unwrap_or(id.as_str())
                .to_owned(),
            // A canonical reference (`{palette.plane.bg}`, what a Theme document holds since
            // format 7) reads as the `var(--bg)` the evaluator understands.
            raw: loof_style::derive::substitute_value_refs(value),
        })
        .collect();
    Layer {
        origin: Origin::Theme,
        declarations,
    }
}

/// Number of declarations of the Theme layer whose CSS name is the alias of no registry
/// parameter: an unresolved migration key or an id with no CSS alias, counted
/// here as a diagnostic rather than reported as a resolution error.
fn count_unknown_declarations(layers: &[Layer]) -> usize {
    let registry = loof_style::registry::Registry;
    layers
        .iter()
        .filter(|layer| layer.origin != Origin::Registry)
        .flat_map(|layer| layer.declarations.iter())
        // A parameter without a CSS name is declared under its id (`dock.background.neon.enabled`):
        // that is a registry parameter, not an outside variable.
        .filter(|declaration| {
            registry.by_alias(&declaration.name).is_none()
                && registry.param(&declaration.name).is_none()
        })
        .count()
}

/// A layer of the composition as the pile keeps it: its identifier, where it applies (`None`:
/// everywhere) and its sparse document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StackLayer {
    pub id: String,
    pub targets: Option<Vec<String>>,
    pub values: BTreeMap<String, String>,
}

/// The Theme a set of layers composes, by the indexes of the layers.
type ComposedThemes = BTreeMap<Vec<usize>, Arc<BTreeMap<String, String>>>;

/// The pile of a composition: the base Theme's document, then the active layers in the
/// order of `active_layers`, global and targeted ones mixed (the last one wins). A surface's Theme
/// is the base with the layers that reach it, composed once and kept for the surfaces that share the
/// same layers: the cost is paid when the composition changes, never per frame.
pub(crate) struct LayerStack {
    base: BTreeMap<String, String>,
    layers: Vec<StackLayer>,
    /// The composed Theme by the indexes of the layers that reached it.
    composed: Mutex<ComposedThemes>,
}

impl LayerStack {
    pub(crate) fn new(base: BTreeMap<String, String>, layers: Vec<StackLayer>) -> Self {
        Self {
            base,
            layers,
            composed: Mutex::new(BTreeMap::new()),
        }
    }

    /// Changes the layers of the pile (a preview puts the draft of a layer in place of its document).
    /// What was composed so far is dropped.
    pub(crate) fn edit(&mut self, change: impl FnOnce(&mut Vec<StackLayer>)) {
        change(&mut self.layers);
        self.composed
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    /// "The most precise wins" for the settings every module type shares: the order of
    /// reading is `this object › this module`, `this object › all its modules`, `all objects › this
    /// module`, `all objects › all their modules`, then the default. The registry's per-type setting
    /// (`modules.<type>.<rest>`) is declared, so a value of it in the base Theme (`all objects › this
    /// module`) would win over a layer that targets an object and sets the shared one
    /// (`modules.common.<rest>`, `this object › all its modules`) under plain layering. So a layer that
    /// targets surfaces (an instance, or `type:dock` / `type:bar`: more precise than the base, which
    /// reaches them all) and sets a shared setting without setting a type's own makes that type follow it,
    /// by a reference in the layer: the layer's own `modules.<type>.<rest>` stays the most precise.
    ///
    /// The shared settings and their types come from the registry (the parameters generated from a
    /// `modules.common` base carry `generated_from` and `module_type`), not from a list written here.
    /// A layer with no targets applies everywhere and shadows nothing: it is read as before.
    fn shared_followers(layer: &BTreeMap<String, String>) -> Vec<(String, String)> {
        static PER_TYPE: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
        let per_type = PER_TYPE.get_or_init(|| {
            loof_style::registry::Registry
                .params()
                .iter()
                .filter(|param| param.module_type.is_some())
                .filter_map(|param| Some((param.generated_from?, param.id)))
                .collect()
        });
        per_type
            .iter()
            .filter(|(shared, own)| layer.contains_key(*shared) && !layer.contains_key(*own))
            .map(|(shared, own)| ((*own).to_owned(), format!("{{{shared}}}")))
            .collect()
    }

    /// The Theme no surface in particular sees: the base and the layers that apply everywhere. What
    /// the popups take, and what Settings shows of itself.
    pub(crate) fn global(&self) -> BTreeMap<String, String> {
        (*self.theme_reaching(None, "")).clone()
    }

    /// The Theme of the surface `surface` of the slice `slice`.
    pub(crate) fn theme_for(
        &self,
        slice: Slice,
        surface: &SurfaceId,
    ) -> Arc<BTreeMap<String, String>> {
        self.theme_reaching(slice.target_type(), surface.as_str())
    }

    fn theme_reaching(&self, kind: Option<&str>, name: &str) -> Arc<BTreeMap<String, String>> {
        let reaching: Vec<usize> = self
            .layers
            .iter()
            .enumerate()
            .filter(|(_, layer)| crate::themes::layer_reaches(layer.targets.as_deref(), kind, name))
            .map(|(index, _)| index)
            .collect();
        let mut composed = self
            .composed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(known) = composed.get(&reaching) {
            return Arc::clone(known);
        }
        let mut values = self.base.clone();
        for index in &reaching {
            let layer = &self.layers[*index];
            if layer.targets.is_some() {
                values.extend(Self::shared_followers(&layer.values));
            }
            values.extend(layer.values.clone());
        }
        let values = Arc::new(values);
        composed.insert(reaching, Arc::clone(&values));
        values
    }

    /// How many distinct compositions the pile has made so far (the tests of the memo).
    #[cfg(test)]
    pub(crate) fn composed_count(&self) -> usize {
        self.composed.lock().map_or(0, |composed| composed.len())
    }
}

impl Clone for LayerStack {
    fn clone(&self) -> Self {
        Self::new(self.base.clone(), self.layers.clone())
    }
}

impl PartialEq for LayerStack {
    fn eq(&self, other: &Self) -> bool {
        self.base == other.base && self.layers == other.layers
    }
}

impl Eq for LayerStack {}

impl std::fmt::Debug for LayerStack {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LayerStack")
            .field("base", &self.base)
            .field("layers", &self.layers)
            .finish()
    }
}

/// Everything the style of a surface is composed from, read once per restyle: the pile of the
/// composition (the saved one, or the Settings preview in progress). `SettingsState::style_snapshot`
/// builds it. `None` when the Theme library is unavailable: the registry alone styles the surfaces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StyleSnapshot {
    pub stack: Option<LayerStack>,
}

/// The one place the style of a surface is composed: the registry, the
/// Theme and the layers that reach this surface (in the order of the composition), then the
/// Effects. The WebSocket router (`typed_style`) and the Effects watcher (`typed_styles`) both call
/// it, so neither can push a style the other would overwrite.
pub(crate) fn composed_style(
    slice: Slice,
    snapshot: Option<&StyleSnapshot>,
    effects: Option<&crate::effects::EffectRuntime>,
    surface: &SurfaceId,
) -> Style {
    let theme = snapshot
        .and_then(|snapshot| snapshot.stack.as_ref())
        .map(|stack| stack.theme_for(slice, surface));
    let sources = Sources {
        theme: theme.as_deref(),
        effects,
    };
    surface_style_with(slice, &sources, surface)
}

/// Layers, in order: registry defaults, composed Theme (its layers that reach the
/// surface included), then Effects. The free CSS overrides (the Theme's own file,
/// `custom.css`, instance override) are removed; the shell reads no CSS file.
fn layers_with(slice: Slice, sources: &Sources<'_>, surface: &SurfaceId) -> Vec<Layer> {
    let effects = sources
        .effects
        .and_then(|runtime| runtime.effect_css(surface, sources.theme));
    vec![
        loof_style::derive::registry_layer(slice.tokens()),
        theme_layer(sources.theme.map(without_effects).as_deref()),
        effect_layer(slice, &text(&effects)),
    ]
}

/// The Theme a surface is drawn with, without the Effects' settings it carries (`effects.<id>.*`,
/// format 20): the Effects' own `[values]` still drive the surfaces until the profile moves
/// them into the Theme, so a Theme that writes one changes nothing yet.
fn without_effects(theme: &BTreeMap<String, String>) -> Cow<'_, BTreeMap<String, String>> {
    let effect = |id: &String| id.starts_with("effects.");
    if !theme.keys().any(effect) {
        return Cow::Borrowed(theme);
    }
    Cow::Owned(
        theme
            .iter()
            .filter(|(id, _)| !effect(id))
            .map(|(id, value)| (id.clone(), value.clone()))
            .collect(),
    )
}

/// The style of a surface from a composed Theme alone, then the Effects.
#[cfg(test)]
pub(crate) fn surface_style(slice: Slice, sources: &Sources<'_>, surface: &SurfaceId) -> Style {
    surface_style_with(slice, sources, surface)
}

fn surface_style_with(slice: Slice, sources: &Sources<'_>, surface: &SurfaceId) -> Style {
    // Optional Effect tokens stay absent as long as their Effect is inactive.
    let mut tokens = slice.tokens().to_vec();
    if matches!(slice, Slice::Bar | Slice::Dock) {
        tokens.extend(loof_style::systray::drag());
    }
    if matches!(slice, Slice::Dock) {
        tokens.extend(loof_style::dock::app_response());
        tokens.extend(loof_style::dock::organic_motion());
    }
    if matches!(slice, Slice::Popup) {
        tokens.extend(popup::motion_tokens());
        tokens.extend(popup::liquid_tokens());
    }
    // Weather reaches every kind of surface: a Bar, a Dock and the popups read its wind, its
    // rain and its lightning.
    tokens.extend(loof_style::weather::tokens());
    let built_layers = layers_with(slice, sources, surface);
    let unknown = count_unknown_declarations(&built_layers);
    if unknown > 0 {
        eprintln!(
            "[loof-core] style {surface}: {unknown} local variable(s) outside the registry (ignored by Style)"
        );
    }
    let style = loof_style::resolve(&tokens, &built_layers);
    for issue in &style.issues {
        eprintln!(
            "[loof-core] style {surface}: {} ({:?}) ignored — {}",
            issue.token, issue.origin, issue.message
        );
    }
    style
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_style::Value;

    fn surface() -> SurfaceId {
        SurfaceId::new_public("dock").unwrap()
    }

    /// Canonical id for a still-aliased legacy CSS custom-property name (`loof_style::Style` is
    /// indexed by id) — panics if the name isn't a known alias, which is what
    /// these tests want: a typo here should fail loudly, not silently miss the token.
    fn id_of(css_name: &str) -> &'static str {
        loof_style::registry::Registry
            .by_alias(css_name)
            .unwrap_or_else(|| panic!("unknown alias: {css_name}"))
            .id
    }

    fn theme_map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(css_name, value)| (id_of(css_name).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// A pile: the base Theme's values, then the layers in order, each with the targets it has (`None`:
    /// everywhere).
    /// A layer of a test pile: where it applies, and its values.
    type PileLayer<'a> = (Option<&'a [&'a str]>, &'a [(&'a str, &'a str)]);

    fn pile(base: &[(&str, &str)], layers: &[PileLayer<'_>]) -> StyleSnapshot {
        StyleSnapshot {
            stack: Some(LayerStack::new(
                map(base),
                layers
                    .iter()
                    .enumerate()
                    .map(|(index, (targets, values))| StackLayer {
                        id: format!("layer-{index}"),
                        targets: targets
                            .map(|list| list.iter().map(|target| (*target).to_owned()).collect()),
                        values: map(values),
                    })
                    .collect(),
            )),
        }
    }

    fn dock(name: &str) -> SurfaceId {
        SurfaceId::new_public(name).unwrap()
    }

    fn icon_size(snapshot: &StyleSnapshot, slice: Slice, surface: &SurfaceId) -> Option<Value> {
        composed_style(slice, Some(snapshot), None, surface).get("dock.items.icon-size")
    }

    /// Registry, then the Theme and the layers that reach the surface, then the Effects.
    #[test]
    fn a_layer_sits_between_the_theme_and_the_effects() {
        let size = id_of("--icon-size");
        let snapshot = pile(
            &[(size, "40px")],
            &[(Some(&["type:dock"]), &[(size, "50px")])],
        );
        let theme = snapshot
            .stack
            .as_ref()
            .unwrap()
            .theme_for(Slice::Dock, &surface());
        let sources = Sources {
            theme: Some(&theme),
            effects: None,
        };
        let origins: Vec<Origin> = layers_with(Slice::Dock, &sources, &surface())
            .iter()
            .map(|layer| layer.origin)
            .collect();
        assert_eq!(
            origins,
            [Origin::Registry, Origin::Theme, Origin::Effect],
            "the layers of the Theme are one pass, in the order of the composition"
        );
        let resolve = |effect: Option<&str>| {
            let mut layers = layers_with(Slice::Dock, &sources, &surface());
            if let Some(css) = effect {
                layers.last_mut().unwrap().declarations =
                    loof_style::css::extract(css, &[":root"]).declarations;
            }
            loof_style::resolve(Slice::Dock.tokens(), &layers).get(size)
        };
        assert_eq!(resolve(None), Some(Value::Length(50.)));
        // An Effect is over the layer: it wins.
        assert_eq!(
            resolve(Some(":root { --icon-size: 60px; }")),
            Some(Value::Length(60.))
        );
    }

    /// A reference in the layer follows the Theme, a literal does not.
    #[test]
    fn a_reference_in_a_layer_follows_the_theme_and_a_literal_does_not() {
        let radius = |theme_small: &str, layer: &[(&str, &str)]| {
            let snapshot = pile(
                &[("shape.radius-sm", theme_small)],
                &[(Some(&["type:dock"]), layer)],
            );
            composed_style(Slice::Dock, Some(&snapshot), None, &surface()).get("dock.items.radius")
        };
        let reference = [("dock.items.radius", "{shape.radius-sm}")];
        let literal = [("dock.items.radius", "7px")];
        assert_eq!(radius("5px", &reference), Some(Value::Length(5.)));
        assert_eq!(
            radius("9px", &reference),
            Some(Value::Length(9.)),
            "it follows"
        );
        assert_eq!(radius("5px", &literal), Some(Value::Length(7.)));
        assert_eq!(
            radius("9px", &literal),
            Some(Value::Length(7.)),
            "it does not"
        );
    }

    /// A layer reaches an instance by name, or every instance of a type; the popups, which are one
    /// surface for all of them, only take the layers that apply everywhere.
    #[test]
    fn a_layer_reaches_an_instance_or_a_type_and_the_popups_only_the_global_ones() {
        let key = "dock.items.icon-size";
        let by_name = pile(&[], &[(Some(&["dock-right"]), &[(key, "50px")])]);
        let (right, left) = (dock("dock-right"), dock("dock-left"));
        assert_eq!(
            icon_size(&by_name, Slice::Dock, &right),
            Some(Value::Length(50.))
        );
        assert_eq!(
            icon_size(&by_name, Slice::Dock, &left),
            Some(Value::Length(32.)),
            "another instance"
        );
        assert_eq!(
            icon_size(&by_name, Slice::Popup, &right),
            None,
            "a popup takes no targeted layer, whatever its name"
        );
        let by_type = pile(&[], &[(Some(&["type:dock"]), &[(key, "50px")])]);
        assert_eq!(
            icon_size(&by_type, Slice::Dock, &right),
            Some(Value::Length(50.))
        );
        assert_eq!(
            icon_size(&by_type, Slice::Dock, &left),
            Some(Value::Length(50.))
        );
        // A layer aimed at the Docks says nothing to a Status bar of the same name.
        let bar = composed_style(Slice::Bar, Some(&by_type), None, &dock("dock-right"));
        assert_eq!(bar.get(key), None);
        // A popup token: a layer that applies everywhere reaches it, one that is aimed at an instance
        // does not, whatever the name of the popup.
        let warn = "palette.feedback.warn";
        let flyout = dock("flyout");
        let plain = composed_style(Slice::Popup, Some(&pile(&[], &[])), None, &flyout);
        let global = pile(&[], &[(None, &[(warn, "#112233")])]);
        assert_ne!(
            composed_style(Slice::Popup, Some(&global), None, &flyout),
            plain
        );
        let aimed = pile(
            &[],
            &[(Some(&["flyout", "type:dock"]), &[(warn, "#112233")])],
        );
        assert_eq!(
            composed_style(Slice::Popup, Some(&aimed), None, &flyout),
            plain
        );
    }

    /// An instance named like its type is an instance: the layer that names it reaches it alone, and
    /// the type has a form of its own (`type:dock`) that reaches them all.
    #[test]
    fn an_instance_named_dock_is_not_the_docks() {
        let key = "dock.items.icon-size";
        let (named, other) = (dock("dock"), dock("dock-b"));
        let alone = pile(&[], &[(Some(&["dock"]), &[(key, "50px")])]);
        assert_eq!(
            icon_size(&alone, Slice::Dock, &named),
            Some(Value::Length(50.))
        );
        assert_eq!(
            icon_size(&alone, Slice::Dock, &other),
            Some(Value::Length(32.))
        );
        let all = pile(&[], &[(Some(&["type:dock"]), &[(key, "50px")])]);
        assert_eq!(
            icon_size(&all, Slice::Dock, &named),
            Some(Value::Length(50.))
        );
        assert_eq!(
            icon_size(&all, Slice::Dock, &other),
            Some(Value::Length(50.))
        );
        // A layer on the Status bars leaves a Dock called `bar` alone.
        let bars = pile(&[], &[(Some(&["type:bar"]), &[(key, "50px")])]);
        assert_eq!(
            icon_size(&bars, Slice::Dock, &dock("bar")),
            Some(Value::Length(32.))
        );
    }

    /// "The most precise wins" for the settings every module type shares: a layer that
    /// targets an object and sets the shared setting moves every type's own value of the base Theme.
    #[test]
    fn a_targeted_layer_sets_the_shared_setting_over_the_base_value_of_a_type() {
        use loof_style::Rgba;
        let color = |hex: &str| {
            let hex = hex.trim_start_matches('#');
            let channel =
                |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap() as f32 / 255.;
            Value::AutoColor(Some(Rgba::new(channel(0), channel(2), channel(4), 1.)))
        };
        let read = |snapshot: &StyleSnapshot, bar: &str, id: &str| {
            composed_style(Slice::Bar, Some(snapshot), None, &dock(bar)).get(id)
        };
        let (own, shared) = ("modules.datetime.icon-color", "modules.common.icon-color");
        // The base Theme sets Date & time for every object: `all objects › this module`.
        let base = [(own, "#aa0000")];

        // A layer on one Bar sets `all its modules`: that Bar takes it, another Bar keeps the base.
        let one_bar = pile(&base, &[(Some(&["bar-a"]), &[(shared, "#0000bb")])]);
        assert_eq!(read(&one_bar, "bar-a", own), Some(color("#0000bb")));
        assert_eq!(read(&one_bar, "bar-b", own), Some(color("#aa0000")));
        // The same through the type of the objects.
        let all_bars = pile(&base, &[(Some(&["type:bar"]), &[(shared, "#0000bb")])]);
        assert_eq!(read(&all_bars, "bar-b", own), Some(color("#0000bb")));
        // Every other type follows the shared setting too, base or not.
        assert_eq!(
            read(&one_bar, "bar-a", "modules.cpu.icon-color"),
            Some(color("#0000bb"))
        );

        // If the layer also sets the module, `this object › this module` wins.
        let both = pile(
            &base,
            &[(Some(&["bar-a"]), &[(shared, "#0000bb"), (own, "#00cc00")])],
        );
        assert_eq!(read(&both, "bar-a", own), Some(color("#00cc00")));
        assert_eq!(
            read(&both, "bar-a", "modules.cpu.icon-color"),
            Some(color("#0000bb"))
        );

        // A layer that applies everywhere is no more precise than the base: it shadows nothing.
        let everywhere = pile(&base, &[(None, &[(shared, "#0000bb")])]);
        assert_eq!(read(&everywhere, "bar-a", own), Some(color("#aa0000")));
        assert_eq!(
            read(&everywhere, "bar-a", "modules.cpu.icon-color"),
            Some(color("#0000bb"))
        );
    }

    /// The order is one for global and targeted layers alike: the last layer wins, whatever it
    /// reaches.
    #[test]
    fn a_global_layer_after_a_targeted_one_covers_it_and_before_it_does_not() {
        let key = "dock.items.icon-size";
        let (right, left) = (dock("dock-right"), dock("dock-left"));
        let covered = pile(
            &[(key, "30px")],
            &[
                (Some(&["dock-right"]), &[(key, "50px")]),
                (None, &[(key, "60px")]),
            ],
        );
        assert_eq!(
            icon_size(&covered, Slice::Dock, &right),
            Some(Value::Length(60.))
        );
        assert_eq!(
            icon_size(&covered, Slice::Dock, &left),
            Some(Value::Length(60.))
        );
        let kept = pile(
            &[(key, "30px")],
            &[
                (None, &[(key, "60px")]),
                (Some(&["dock-right"]), &[(key, "50px")]),
            ],
        );
        assert_eq!(
            icon_size(&kept, Slice::Dock, &right),
            Some(Value::Length(50.))
        );
        assert_eq!(
            icon_size(&kept, Slice::Dock, &left),
            Some(Value::Length(60.))
        );
        // The Theme that reaches no surface in particular is the base and the global layers.
        assert_eq!(kept.stack.unwrap().global()[key], "60px");
    }

    /// A layer takes any key of the Theme. One the surface does not read is without effect
    /// on it. A key of the Applications module, in a layer aimed at one Dock, changes that Dock's
    /// style, and neither another Dock's nor a Status bar's.
    #[test]
    fn a_common_module_key_in_a_layer_changes_only_the_docks_it_targets() {
        // The idle opacity still follows its module's root (the treatment itself is the object's).
        let tint = "modules.applications.icons.idle-opacity";
        let snapshot = pile(&[], &[(Some(&["dock-right"]), &[(tint, "0.4")])]);
        let (right, left, top) = (dock("dock-right"), dock("dock-left"), dock("top-bar"));
        let read = |slice, surface: &SurfaceId, id: &str| {
            composed_style(slice, Some(&snapshot), None, surface).get(id)
        };
        let dock_key = format!("dock.{tint}");
        let bar_key = format!("bar.{tint}");
        let before = pile(&[], &[]);
        let default = composed_style(Slice::Dock, Some(&before), None, &left).get(&dock_key);
        assert!(default.is_some(), "the Dock reads {dock_key}");
        assert_eq!(
            read(Slice::Dock, &right, &dock_key),
            Some(Value::Number(0.4)),
            "the Dock the layer targets"
        );
        assert_eq!(
            read(Slice::Dock, &left, &dock_key),
            default,
            "another Dock is unchanged"
        );
        let bar_default = composed_style(Slice::Bar, Some(&before), None, &top).get(&bar_key);
        assert!(bar_default.is_some(), "the Status bar reads {bar_key}");
        assert_eq!(
            read(Slice::Bar, &top, &bar_key),
            bar_default,
            "a Status bar is unchanged"
        );
        // And the key does nothing where nobody reads it: no error, no change.
        let popup = composed_style(Slice::Popup, Some(&snapshot), None, &right);
        let plain = composed_style(Slice::Popup, Some(&before), None, &right);
        assert_eq!(popup, plain);
    }

    /// The composition of a surface is made once for the surfaces that share the same layers.
    #[test]
    fn a_composition_is_made_once_for_the_surfaces_that_share_its_layers() {
        let snapshot = pile(
            &[],
            &[
                (None, &[("dock.items.icon-size", "40px")]),
                (Some(&["dock-right"]), &[("dock.items.icon-size", "50px")]),
            ],
        );
        let stack = snapshot.stack.as_ref().unwrap();
        for name in ["dock-left", "dock-a", "dock-b"] {
            let _ = stack.theme_for(Slice::Dock, &dock(name));
        }
        assert_eq!(
            stack.composed_count(),
            1,
            "the three Docks no layer targets"
        );
        let _ = stack.theme_for(Slice::Dock, &dock("dock-right"));
        let _ = stack.theme_for(Slice::Dock, &dock("dock-right"));
        let _ = stack.theme_for(Slice::Popup, &dock("flyout"));
        assert_eq!(
            stack.composed_count(),
            2,
            "one more for the Dock a layer targets; the popups share the first set's result"
        );
        // Editing the pile (a preview) drops what was made.
        let mut edited = stack.clone();
        edited.edit(|layers| layers.clear());
        assert_eq!(edited.composed_count(), 0);
    }

    /// A Theme may carry its Effects' settings, but they reach no surface
    /// yet; the Effects' own values still draw them.
    #[test]
    fn an_effect_setting_in_the_theme_changes_no_surface_yet() {
        let plain = BTreeMap::from([("bar.background".to_owned(), "#123456".to_owned())]);
        let mut carrying = plain.clone();
        for (id, value) in [
            ("effects.liquid.amount", "5"),
            ("effects.liquid.flyout", "1"),
            ("effects.systray-drag.pickup-scale", "1.5"),
            ("effects.dock-organic-motion.magnification", "2"),
            ("effects.surface-motion.enter-duration", "900"),
        ] {
            carrying.insert(id.to_owned(), value.to_owned());
        }
        for slice in [Slice::Dock, Slice::Bar, Slice::Popup] {
            let style = |theme| {
                let sources = Sources {
                    theme: Some(theme),
                    effects: None,
                };
                surface_style(slice, &sources, &surface())
            };
            let (before, after) = (style(&plain), style(&carrying));
            // The Effects' optional tokens stay absent, and every other one is unchanged.
            assert_eq!(before.values.len(), after.values.len());
            for id in after.values.keys() {
                assert!(!id.starts_with("effects."), "{id} reached the surface");
                assert_eq!(before.get(id), after.get(id), "{id}");
            }
        }
        assert!(matches!(without_effects(&plain), Cow::Borrowed(_)));
    }

    #[test]
    fn the_starter_css_resolves_every_dock_token_without_issue() {
        let sources = Sources {
            theme: None,
            effects: None,
        };
        let style = surface_style(Slice::Dock, &sources, &surface());
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        let missing: Vec<&str> = dock::tokens()
            .iter()
            .map(|token| token.id)
            .filter(|id| !style.values.contains_key(*id))
            .collect();
        assert!(missing.is_empty(), "tokens without a value: {missing:?}");
        assert_eq!(style.get(id_of("--icon-size")), Some(Value::Length(32.)));
        assert_eq!(style.get(id_of("--wave-scale")), Some(Value::Number(1.)));
    }

    /// The icon treatment of an object (`bar.app-icons.*`, `dock.app-icons.*`, keys by
    /// identifier as the editor writes them) reaches the tokens the host reads for every app icon
    /// of that object: Applications, the Tray and, on a Bar, Active window.
    #[test]
    fn the_icon_treatment_of_an_object_reaches_all_its_app_icons() {
        let fields = [
            ("enabled", "1", Value::Number(1.)),
            ("tint", "73", Value::Number(73.)),
            ("saturation", "41", Value::Number(41.)),
            ("brightness", "133", Value::Number(133.)),
            ("contrast", "77", Value::Number(77.)),
            ("grayscale", "35", Value::Number(35.)),
            (
                "tint-color",
                "#ff0000",
                Value::Color(loof_style::Rgba::new(1., 0., 0., 1.)),
            ),
        ];
        for (slice, object, modules) in [
            (
                Slice::Dock,
                "dock",
                &["dock.modules.applications.icons", "dock.modules.tray.icons"][..],
            ),
            (
                Slice::Bar,
                "bar",
                &[
                    "bar.modules.applications.icons",
                    "bar.modules.tray.icons",
                    "modules.active-window.icons",
                ][..],
            ),
        ] {
            let theme: BTreeMap<String, String> = fields
                .iter()
                .map(|(field, raw, _)| (format!("{object}.app-icons.{field}"), (*raw).to_owned()))
                .collect();
            let sources = Sources {
                theme: Some(&theme),
                effects: None,
            };
            let style = surface_style(slice, &sources, &surface());
            assert!(style.issues.is_empty(), "{:#?}", style.issues);
            for module in modules {
                for (field, _, expected) in &fields {
                    let id = format!("{module}.{field}");
                    assert_eq!(style.get(&id), Some(*expected), "{id} follows {object}");
                }
            }
        }
    }

    /// A module that has its own treatment (its variation points at its root, as Settings
    /// writes it) keeps it; the other modules of the object keep following the object.
    #[test]
    fn a_module_with_its_own_icon_treatment_stays_apart_from_its_object() {
        for (object, slice) in [("bar", Slice::Bar), ("dock", Slice::Dock)] {
            let theme: BTreeMap<String, String> = [
                (format!("{object}.app-icons.enabled"), "1"),
                (format!("{object}.app-icons.tint"), "40"),
                ("modules.tray.icons.tint".to_owned(), "73"),
                (
                    format!("{object}.modules.tray.icons.tint"),
                    "{modules.tray.icons.tint}",
                ),
            ]
            .into_iter()
            .map(|(id, value)| (id, value.to_owned()))
            .collect();
            let sources = Sources {
                theme: Some(&theme),
                effects: None,
            };
            let style = surface_style(slice, &sources, &surface());
            assert!(style.issues.is_empty(), "{:#?}", style.issues);
            let tint = |module: &str| style.get(&format!("{object}.modules.{module}.icons.tint"));
            assert_eq!(tint("tray"), Some(Value::Number(73.)), "{object}: its own");
            assert_eq!(
                tint("applications"),
                Some(Value::Number(40.)),
                "{object}: Applications keeps following the {object}"
            );
        }
    }

    /// The Theme document (id-keyed, as the editor writes it) reaches the Dock's Style
    /// under the merged Background node: the tint under `dock.background.color`, and Neon contours and
    /// Chromatic motion as the Shell's value until the Dock overrides it. The Bar keeps the Shell's own.
    #[test]
    fn the_dock_background_node_reaches_the_dock_style() {
        let theme: BTreeMap<String, String> = [
            ("dock.background.color", "#10203040"),
            ("shell.neon.enabled", "1"),
            ("shell.neon.intensity", "1.6"),
            ("shell.chromatic-motion.speed", "2"),
            ("dock.background.neon.intensity", "0.4"),
        ]
        .into_iter()
        .map(|(id, value)| (id.to_owned(), value.to_owned()))
        .collect();
        let sources = Sources {
            theme: Some(&theme),
            effects: None,
        };
        let dock = surface_style(Slice::Dock, &sources, &surface());
        assert!(dock.issues.is_empty(), "{:#?}", dock.issues);
        assert_eq!(
            dock.get("dock.background.color"),
            Some(Value::Color(loof_style::Rgba::new(
                16. / 255.,
                32. / 255.,
                48. / 255.,
                64. / 255.
            )))
        );
        // Not overridden by the Dock: the Shell's value.
        assert_eq!(
            dock.get("dock.background.neon.enabled"),
            Some(Value::Number(1.))
        );
        assert_eq!(
            dock.get("dock.background.chromatic-motion.speed"),
            Some(Value::Number(2.))
        );
        // Overridden by the Dock alone.
        assert_eq!(
            dock.get("dock.background.neon.intensity"),
            Some(Value::Number(0.4))
        );
        let bar = surface_style(Slice::Bar, &sources, &surface());
        assert_eq!(bar.get("shell.neon.intensity"), Some(Value::Number(1.6)));
    }

    #[test]
    fn an_explicit_theme_value_overrides_the_registry_default() {
        let theme = theme_map(&[("--icon-size", "48px")]);
        let sources = Sources {
            theme: Some(&theme),
            effects: None,
        };
        let style = surface_style(Slice::Dock, &sources, &surface());
        assert_eq!(style.values[id_of("--icon-size")].value, Value::Length(48.));
        assert_eq!(style.values[id_of("--icon-size")].origin, Origin::Theme);
        // A token not declared by the composed Theme keeps the registry default.
        assert_eq!(style.values[id_of("--dock-gap")].origin, Origin::Registry);
    }

    /// A canonical reference (`{palette.plane.bg}`, what a Theme document holds since
    /// format 7 and what « Link to… » writes) renders exactly like the `var(--bg)` it replaces, alone or
    /// inside an expression.
    #[test]
    fn a_canonical_reference_in_a_theme_value_resolves_like_the_var_it_replaces() {
        let resolved = |shadow: &str, gap: &str| {
            let theme = theme_map(&[
                ("--bg", "#112233"),
                ("--radius-sm", "6px"),
                ("--dock-item-shadow-color", shadow),
                ("--dock-gap", gap),
            ]);
            let sources = Sources {
                theme: Some(&theme),
                effects: None,
            };
            let style = surface_style(Slice::Dock, &sources, &surface());
            assert!(style.issues.is_empty(), "{:#?}", style.issues);
            (
                style.get(id_of("--dock-item-shadow-color")),
                style.get(id_of("--dock-gap")),
            )
        };
        let legacy = resolved("var(--bg)", "calc(var(--radius-sm) + 2px)");
        let canonical = resolved("{palette.plane.bg}", "calc(var({shape.radius-sm}) + 2px)");
        assert_eq!(legacy, canonical);
        assert_eq!(legacy.1, Some(Value::Length(8.)));
        assert!(matches!(legacy.0, Some(Value::Color(_))));
    }

    #[test]
    fn a_theme_value_not_recognized_as_an_alias_is_ignored_as_a_local_variable() {
        // A migration key never resolved: kept in the map, but with no effect on
        // `Style` — logged as a local variable outside the registry, not an error.
        let mut theme = theme_map(&[("--icon-size", "48px")]);
        theme.insert("--totally-made-up-token".to_owned(), "1".to_owned());
        let sources = Sources {
            theme: Some(&theme),
            effects: None,
        };
        let style = surface_style(Slice::Dock, &sources, &surface());
        assert_eq!(style.values[id_of("--icon-size")].value, Value::Length(48.));
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
    }

    #[test]
    fn settings_material_preview_reaches_each_gpui_surface() {
        let theme = theme_map(&[
            ("--shell-background-material", "mica-alt"),
            ("--bar-background-material", "acrylic"),
            (
                "--dock-background-material",
                "var(--shell-background-material)",
            ),
            ("--shell-background-blur-radius", "7px"),
            (
                "--bar-background-blur-radius",
                "var(--shell-background-blur-radius)",
            ),
            (
                "--dock-background-blur-radius",
                "var(--shell-background-blur-radius)",
            ),
        ]);
        let sources = Sources {
            theme: Some(&theme),
            effects: None,
        };
        let dock = surface_style(Slice::Dock, &sources, &surface());
        let bar = surface_style(Slice::Bar, &sources, &surface());
        assert_eq!(
            dock.get(id_of("--dock-background-material")),
            Some(Value::Material(loof_style::Material::MicaAlt))
        );
        assert_eq!(
            bar.get(id_of("--bar-background-material")),
            Some(Value::Material(loof_style::Material::Acrylic))
        );
        assert_eq!(
            dock.get(id_of("--dock-background-blur-radius")),
            Some(Value::Length(7.))
        );
        assert_eq!(
            bar.get(id_of("--bar-background-blur-radius")),
            Some(Value::Length(7.))
        );
    }

    #[test]
    fn the_icon_pack_of_a_theme_reaches_the_bar_modules_it_does_not_set_apart() {
        // A Theme document is a flat map of canonical ids: the foundation moves every module's pack,
        // and a module that names its own keeps it.
        let theme: BTreeMap<String, String> = [
            ("icons.pack", "lucide"),
            ("modules.net.icon.pack", "phosphor"),
        ]
        .into_iter()
        .map(|(id, value)| (id.to_owned(), value.to_owned()))
        .collect();
        let sources = Sources {
            theme: Some(&theme),
            effects: None,
        };
        let style = surface_style(Slice::Bar, &sources, &surface());
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        let pack = |id: &str| style.get(id);
        assert_eq!(
            pack("modules.cpu.icon.pack"),
            Some(Value::IconPack(loof_style::IconPack::Lucide))
        );
        assert_eq!(
            pack("modules.net.icon.pack"),
            Some(Value::IconPack(loof_style::IconPack::Phosphor))
        );
        // Without a Theme key, gloof's own glyphs.
        let bare = surface_style(
            Slice::Bar,
            &Sources {
                theme: None,
                effects: None,
            },
            &surface(),
        );
        assert_eq!(
            // The Bar reads its own variation of the module's pack.
            bare.get("bar.modules.vol.icon.pack"),
            Some(Value::IconPack(loof_style::IconPack::Gloof))
        );
    }

    #[test]
    fn the_starter_css_resolves_every_bar_token_without_issue() {
        let sources = Sources {
            theme: None,
            effects: None,
        };
        let style = surface_style(Slice::Bar, &sources, &surface());
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        let missing: Vec<&str> = loof_style::bar::tokens()
            .iter()
            .map(|token| token.id)
            .filter(|id| !style.values.contains_key(*id))
            .collect();
        assert!(missing.is_empty(), "tokens without a value: {missing:?}");
    }

    #[test]
    fn the_starter_css_resolves_every_popup_token_without_issue() {
        let sources = Sources {
            theme: None,
            effects: None,
        };
        let style = surface_style(Slice::Popup, &sources, &surface());
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        let missing: Vec<&str> = loof_style::popup::tokens()
            .iter()
            .map(|token| token.id)
            .filter(|id| !style.values.contains_key(*id))
            .collect();
        assert!(missing.is_empty(), "tokens without a value: {missing:?}");
        // The `--popup-surface-*` → `--panel-*` cascade is followed: the Panel inherits the common
        // background.
        assert_eq!(
            style.get(loof_style::popup::panel().background_material.id),
            style.get(loof_style::popup::flyout().background_material.id)
        );
    }
}

/// Iso comparison of the registry-based (registry-derived, id-indexed) resolution against the
/// golden fixtures (`tests/fixtures/style-golden/*.txt`, CSS-name-keyed, frozen: **not**
/// regenerated here — `LOOF_BLESS` is gone). Each committed `--css-name = Debug(Value)`
/// line is translated to its canonical id via `Registry::by_alias` and compared against the new
/// resolution's `Style::get(id)`, for each of the 9 cases (Starter alone + the 8 built-in Themes,
/// `crate::themes::bundled_theme_overrides`, applied as activation writes them).
/// The Theme layer is built directly from an id-keyed `BTreeMap` (no more temp `theme.css`
/// file) — this is also the proof that the migration to a CSS-less shell renders identically.
///
/// Two things a bare name → id swap doesn't cover on its own:
/// - A handful of names the old fixtures share between Bar and Dock (`--separator-width`,
///   `--bar-application-icon-*`) now resolve through the per-object heir instead of the
///   shared parent itself (`bar.modules.separator.width` rather than `modules.separator.width`,
///   whose `consumers` are now empty — see `resolved`). Their value is unchanged: the heir's
///   default is a pure `{alias}` to that same parent. This is also the "the 29 new tokens
///   equal their common parent's golden value" check, for free, since the heir *is* one of the 29.
///
/// The Surface animation parameters (`--flyout-enter-*` and the like) are gone from the fixtures: they
/// left the Theme for the Effect Popup motion, which has its own tests.
///
/// Part of the fixtures was rewritten once: the opacities that left the registry are gone from
/// them, the colours that took over an alpha carry it, and the opacity of a layer reads 1 (the alpha of
/// the tint is the colour's). Nothing else moved. That what the shell *draws* did not change is not
/// proved here but by `crate::effective_golden`, against a golden of the drawn colours taken before.
///
/// The layer opacities left the fixtures: they all read 1, and the alpha of a
/// tint was already the colour's.
///
/// Format 18 split the Dock's radius and the border widths of the Dock and of the popups
/// into sides and corners. The fixtures are not touched: the names they hold for those keys
/// (`--dock-radius`, `--dock-border`, `--flyout-border-width`, ...) are read as each of the members
/// that replaced them (`since_format_18`), which all resolve to the recorded value.
///
/// Six settings of Custom Glass left the fixtures (angle, zoom, edge refraction, colour
/// spread, colour bleed, edge light): they fed the graph of Direct2D effects, which the shader pass
/// replaced, and nothing reads them any more. Their keys left the registry.
///
/// So did the five `--*-glass-highlight-opacity` lines (bar, dock, flyout, overlay, panel), out of the
/// fixtures: the diagonal reflection over a material is gone and nothing reads it. Its keys left
/// the registry.
#[cfg(test)]
mod golden {
    use super::*;
    use loof_style::Value;
    use loof_style::registry::Registry;
    use std::fs;

    fn surface_id() -> SurfaceId {
        SurfaceId::new_public("dock").unwrap()
    }

    fn theme_values(overrides: &[(&str, &str)]) -> BTreeMap<String, String> {
        overrides
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn fixtures_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/style-golden")
    }

    /// Parses a committed fixture's `[section]` blocks into `section -> {css_name: debug_value}`.
    fn parse_fixture(text: &str) -> BTreeMap<&str, BTreeMap<&str, &str>> {
        let mut sections: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
        let mut current = "";
        for line in text.lines() {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                current = name;
                sections.entry(current).or_default();
            } else if let Some((name, value)) = line.split_once(" = ") {
                sections.entry(current).or_default().insert(name, value);
            }
        }
        sections
    }

    /// `css_name`'s value in `style`: directly through `Registry::by_alias` when that param is
    /// still its own token, or through its heir under `slice_prefix` when the registry moved
    /// direct consumption to a per-object id (the shared `modules.separator.*`/
    /// `modules.applications.icons.*` parents, whose `consumers` are empty). Returns the
    /// resolved id alongside its value.
    fn resolved<'a>(
        style: &Style,
        css_name: &str,
        slice_prefix: &str,
        registry: &'a Registry,
    ) -> Option<(&'a str, Value)> {
        let param = registry.by_alias(css_name)?;
        if let Some(value) = style.get(param.id) {
            return Some((param.id, value));
        }
        registry
            .heirs(param.id)
            .into_iter()
            .find(|heir| heir.starts_with(slice_prefix))
            .and_then(|heir| style.get(heir).map(|value| (heir, value)))
    }

    /// The golden is frozen with the CSS names of its time. Format 18 split eight keys into
    /// their sides or corners, and the CSS name of each left the registry with its key (the Dock's
    /// composed border and radius, which fed the host with one value, are gone too). A name of the
    /// golden that was one of them stands for all the members now: each must resolve to the value the
    /// golden recorded, which is what a Theme that wrote the key got on every side before. `None` for
    /// any other name.
    fn since_format_18(css_name: &str) -> Option<Vec<&'static str>> {
        use crate::themes::SPLIT_FRAME_KEYS;
        let members = |id: &str| {
            SPLIT_FRAME_KEYS
                .iter()
                .find(|key| key.id == id)
                .map(|key| key.members.to_vec())
        };
        match css_name {
            "--dock-radius" => members("dock.frame.radius"),
            "--dock-border" => members("dock.frame.border.width"),
            other => SPLIT_FRAME_KEYS
                .iter()
                .find(|key| key.css == Some(other))
                .map(|key| key.members.to_vec()),
        }
    }

    /// Checks `css_name` of the golden against each member that replaced it (see
    /// [`since_format_18`]). The composed border of the Dock recorded a width and a colour: each width
    /// member is read with the colour of `dock.frame.border.color`.
    fn check_split_name(
        style: &Style,
        css_name: &str,
        members: &[&str],
        old_value: &str,
        theme_id: &str,
        section: &str,
        failures: &mut Vec<String>,
    ) {
        for member in members {
            let new_value = match (css_name, style.get(member)) {
                ("--dock-border", Some(Value::Length(width))) => {
                    match style.get("dock.frame.border.color") {
                        Some(Value::Color(color)) => Some(format!(
                            "{:?}",
                            Value::Border(loof_style::Border { width, color })
                        )),
                        _ => None,
                    }
                }
                (_, Some(value)) => Some(format!("{value:?}")),
                (_, None) => None,
            };
            match new_value {
                None => failures.push(format!(
                    "{theme_id}/[{section}] {css_name}: {member} is missing from the new resolution (golden: {old_value})"
                )),
                Some(new_value) if new_value != old_value => failures.push(format!(
                    "{theme_id}/[{section}] {css_name} ({member}): golden={old_value} new={new_value}"
                )),
                Some(_) => {}
            }
        }
    }

    fn check_section(
        style: &Style,
        slice_prefix: &str,
        old: &BTreeMap<&str, &str>,
        theme_id: &str,
        section: &str,
        failures: &mut Vec<String>,
    ) {
        let registry = Registry;
        for (css_name, old_value) in old {
            if let Some(members) = since_format_18(css_name) {
                check_split_name(
                    style, css_name, &members, old_value, theme_id, section, failures,
                );
                continue;
            }
            match resolved(style, css_name, slice_prefix, &registry) {
                None => failures.push(format!(
                    "{theme_id}/[{section}] {css_name}: missing from the new resolution (golden: {old_value})"
                )),
                Some((id, value)) => {
                    let new_value = format!("{value:?}");
                    if *old_value != new_value {
                        failures.push(format!(
                            "{theme_id}/[{section}] {css_name} ({id}): golden={old_value} new={new_value}"
                        ));
                    }
                }
            }
        }
    }

    /// `--gloof-effect-systray-drag-*` defaults, straight from `gloof-systray-organic-drag`'s
    /// `effect.toml` (`crates/loof-core/assets/effects/gloof-systray-organic-drag/effect.toml`).
    const SYSTRAY_DRAG_DEFAULTS: &str = ":root {
      --gloof-effect-systray-drag-pickup-scale: 1.22;
      --gloof-effect-systray-drag-source-opacity: 0;
      --gloof-effect-systray-drag-ghost-background: var(--chip, rgba(255,255,255,.055));
      --gloof-effect-systray-drag-ghost-radius: 6px;
      --gloof-effect-systray-drag-lift-duration-ms: 140;
      --gloof-effect-systray-drag-drop-duration-ms: 160;
      --gloof-effect-systray-drag-drop-arc: 6px;
      --gloof-effect-systray-drag-neighbor-duration-ms: 150;
      --gloof-effect-systray-drag-landing-duration-ms: 220;
      --gloof-effect-systray-drag-landing-bounce-scale: 1.16;
      --gloof-effect-systray-drag-landing-glow-color: var(--primary-motion, #c887d3);
      --gloof-effect-systray-drag-landing-glow: 10px;
      --gloof-effect-systray-drag-indicator-color: var(--primary-motion, #c887d3);
      --gloof-effect-systray-drag-indicator-glow: 6px;
      --gloof-effect-systray-drag-insertion-duration-ms: 120;
    }";

    /// `--gloof-effect-dock-app-response-*` defaults, straight from `gloof-dock-app-response`'s
    /// `effect.toml` (`crates/loof-core/assets/effects/gloof-dock-app-response/effect.toml`). Newer
    /// than the committed Theme golden too (`the_dock_app_response_...` below).
    const DOCK_APP_RESPONSE_DEFAULTS: &str = ":root {
      --gloof-effect-dock-app-response-launch: bounce;
      --gloof-effect-dock-app-response-focus: press;
      --gloof-effect-dock-app-response-close: deflate;
      --gloof-effect-dock-app-response-unpin: poof;
      --gloof-effect-dock-app-response-ungroup: dislock;
      --gloof-effect-dock-app-response-attention: glow;
      --gloof-effect-dock-app-response-follow: slide;
      --gloof-effect-dock-app-response-follow-duration-ms: 350;
      --gloof-effect-dock-app-response-follow-hide-open-indicator-at-percent: 86;
      --gloof-effect-dock-app-response-follow-stretch-force: 0.025;
      --gloof-effect-dock-app-response-follow-stretch-limit: 5.5;
      --gloof-effect-dock-app-response-follow-inertia: 0.62;
      --gloof-effect-dock-app-response-follow-arrival-impact: 0.0035;
      --gloof-effect-dock-app-response-follow-minimum-arrival-scale: 0.4;
      --gloof-effect-dock-app-response-intensity: 1;
      --gloof-effect-dock-app-response-color: var(--primary-300, #c887d3);
      --gloof-effect-dock-app-response-duration: 600;
      --gloof-effect-dock-app-response-timeout: 10;
      --gloof-effect-dock-app-response-particles: 7;
      --gloof-effect-dock-app-response-spread: 30px;
      --gloof-effect-dock-app-response-attention-color: var(--primary-200, #dab9df);
      --gloof-effect-dock-app-response-attention-period: 1100;
      --gloof-effect-dock-app-response-attention-glow: 13px;
    }";

    /// Magnification/focus-follow/organic-drag moved from CSS text
    /// (`effect.css` + `--gloof-effect-*`) to a `[values]` map writing straight into the generic
    /// `dock.motion.*` runtime hooks (loof-registry) — no more intermediate variable. These three
    /// constants are the "before" reference this golden must leave unchanged: each Effect's
    /// manifest defaults, transcribed by hand exactly like `DOCK_APP_RESPONSE_DEFAULTS`/
    /// `SYSTRAY_DRAG_DEFAULTS` above, but at the *final* target token names a Dock surface actually
    /// renders (`--wave-scale`, `--focus-slide-duration`, `--drag-lift`, …) rather than the
    /// now-gone `--gloof-effect-*` indirection — that indirection was never the thing to keep
    /// stable, the rendered values were.
    const DOCK_MAGNIFICATION_DEFAULTS: &str = ":root {
      --wave-scale: 2;
      --wave-range: 100px;
    }";

    const DOCK_FOCUS_FOLLOW_DEFAULTS: &str = ":root {
      --focus-slide-duration: calc(350 * 1ms);
      --focus-slide-easing: cubic-bezier(.37, 0, .63, 1);
      --focus-open-indicator-hide-at-percent: 86;
      --focus-stretch-force: 0.025;
      --focus-stretch-max: 5.5;
      --focus-stretch-inertia: 0.62;
      --focus-squash-force: 0.0035;
      --focus-squash-min: 0.4;
      --focus-stretch-easing: ease-in-out;
    }";

    const DOCK_ORGANIC_DRAG_DEFAULTS: &str = ":root {
      --drag-organic-enabled: 1;
      --drag-lift: 2;
      --drag-rise: 12px;
      --drag-spring: 0.18;
      --drag-damp: 0.8;
      --drag-tilt: 0.7;
      --drag-tilt-max: 20;
      --drag-relax-duration: calc(160 * 1ms);
      --drag-relax-easing: ease;
      --drag-pop-duration: calc(340 * 1ms);
      --drag-pop-easing: cubic-bezier(.34, 1.56, .64, 1);
    }";

    /// `--gloof-effect-dock-organic-motion-*` defaults, straight from `gloof-dock-organic-motion`'s
    /// `effect.toml`: its two choices.
    const DOCK_ORGANIC_MOTION_DEFAULTS: &str = ":root {
      --gloof-effect-dock-organic-motion-magnification: wave;
      --gloof-effect-dock-organic-motion-drag: organic;
    }";

    /// Resolves an optional Effect's tokens with its manifest defaults spliced in as the
    /// `Origin::Effect` layer, on top of the same registry (+ Theme) layers a real surface would
    /// see.
    fn effect_style(
        slice: Slice,
        theme: Option<&BTreeMap<String, String>>,
        tokens: &[Token],
        effect_defaults_css: &str,
    ) -> Style {
        let sources = Sources {
            theme,
            effects: None,
        };
        let mut composed = layers_with(slice, &sources, &surface_id());
        let effect_layer = composed
            .last_mut()
            .expect("layers() always returns [Registry, Theme, Effect]");
        debug_assert_eq!(effect_layer.origin, Origin::Effect);
        effect_layer.declarations =
            loof_style::css::extract(effect_defaults_css, &[":root"]).declarations;
        let style = loof_style::resolve(tokens, &composed);
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        style
    }

    /// These fixtures are frozen, this test never regenerates them: `LOOF_BLESS` is gone.
    #[test]
    fn new_resolution_matches_the_committed_golden() {
        let dir = fixtures_dir();
        // The goldens predate format 23: a Theme of that time that says nothing of the border
        // of its Bar has the former defaults written, and renders as it did.
        let mut starter = BTreeMap::new();
        crate::theme_bar_border::freeze_former_defaults(&mut starter);
        let mut cases: Vec<(String, BTreeMap<String, String>)> =
            vec![("starter".to_owned(), starter)];
        for (id, overrides) in crate::themes::bundled_theme_overrides()
            .filter(|(id, _)| !crate::themes::BORN_AFTER_THE_GOLDENS.contains(id))
        {
            cases.push((id.to_owned(), theme_values(overrides)));
        }

        let mut failures = Vec::new();
        for (theme_id, theme) in cases {
            let sources = Sources {
                theme: Some(&theme),
                effects: None,
            };
            let bar = surface_style(Slice::Bar, &sources, &surface_id());
            let dock = surface_style(Slice::Dock, &sources, &surface_id());
            let popup = surface_style(Slice::Popup, &sources, &surface_id());
            let systray_drag = effect_style(
                Slice::Bar,
                Some(&theme),
                loof_style::systray::drag(),
                SYSTRAY_DRAG_DEFAULTS,
            );
            // The halo of an application that asks for attention was the Effect `gloof-dock-attention`
            // until it was merged into Dock app response: its colour follows the Theme's primary-200.
            let dock_attention = effect_style(
                Slice::Dock,
                Some(&theme),
                loof_style::dock::app_response(),
                DOCK_APP_RESPONSE_DEFAULTS,
            );

            let fixture_path = dir.join(format!("{theme_id}.txt"));
            let fixture_text = fs::read_to_string(&fixture_path)
                .unwrap_or_else(|_| panic!("missing golden fixture: {}", fixture_path.display()));
            let sections = parse_fixture(&fixture_text);
            let section = |name: &str| {
                sections
                    .get(name)
                    .unwrap_or_else(|| panic!("section missing from the golden: [{name}]"))
            };

            check_section(
                &bar,
                "bar.",
                section("bar"),
                &theme_id,
                "bar",
                &mut failures,
            );
            // Old dock TOKENS also carried the Bar-named icon copy (`--bar-application-icon-*`,
            // The former `use-bar-settings`) as its own resolved value, coincidentally identical
            // to the [bar] section's own value it already duplicates. The registry gives the Dock its
            // own id for those params (`dock.modules.applications.icons.*`, aliased to
            // `--dock-application-icon-*`) instead of silently sharing the Bar's — checking the
            // Bar-named key against the Dock section's own heir would compare two different
            // things that only coincide when no Theme differentiates them.
            let dock_own: BTreeMap<&str, &str> = section("dock")
                .iter()
                .filter(|(name, _)| !name.starts_with("--bar-application-icon-"))
                .map(|(name, value)| (*name, *value))
                .collect();
            check_section(&dock, "dock.", &dock_own, &theme_id, "dock", &mut failures);
            check_section(
                &popup,
                "surfaces.",
                section("popup"),
                &theme_id,
                "popup",
                &mut failures,
            );
            check_section(
                &systray_drag,
                "effects.",
                section("systray-drag"),
                &theme_id,
                "systray-drag",
                &mut failures,
            );
            check_section(
                &dock_attention,
                "effects.",
                section("dock-app-response-attention"),
                &theme_id,
                "dock-app-response-attention",
                &mut failures,
            );
        }
        assert!(
            failures.is_empty(),
            "{} difference(s) from the golden:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// With `Dock app response` active at its manifest defaults, the Dock slice resolves its fifteen
    /// `effects.dock-app-response.*` ids (the ones the GPUI host reads), its six situations as typed
    /// animations (Unpin and Ungroup, once Dock unpin's, and Attention, once Dock attention glow, included)
    /// and its colour as primary-300, the attention one as primary-200; without it none is present.
    #[test]
    fn the_dock_app_response_effect_resolves_its_defaults_and_is_absent_otherwise() {
        let tokens = loof_style::dock::app_response();
        let launch = effect_style(Slice::Dock, None, tokens, DOCK_APP_RESPONSE_DEFAULTS);
        assert_eq!(
            launch.get("effects.dock-app-response.launch"),
            Some(Value::LaunchAnimation(loof_style::LaunchAnimation::Bounce))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.focus"),
            Some(Value::FocusAnimation(loof_style::FocusAnimation::Press))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.close"),
            Some(Value::CloseAnimation(loof_style::CloseAnimation::Deflate))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.unpin"),
            Some(Value::UnpinAnimation(loof_style::UnpinAnimation::Poof))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.ungroup"),
            Some(Value::UngroupAnimation(
                loof_style::UngroupAnimation::Dislock
            ))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.attention"),
            Some(Value::AttentionAnimation(
                loof_style::AttentionAnimation::Glow
            ))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.attention-period"),
            Some(Value::Number(1_100.0))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.attention-glow"),
            Some(Value::Length(13.0))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.attention-color"),
            Some(Value::Color(loof_style::Rgba::new(
                218. / 255.,
                185. / 255.,
                223. / 255.,
                1.
            )))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.particles"),
            Some(Value::Number(7.0))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.spread"),
            Some(Value::Length(30.0))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.intensity"),
            Some(Value::Number(1.0))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.color"),
            Some(Value::Color(loof_style::Rgba::new(
                200. / 255.,
                135. / 255.,
                211. / 255.,
                1.
            )))
        );
        assert_eq!(
            launch.get("effects.dock-app-response.duration"),
            Some(Value::Number(600.0))
        );
        assert_eq!(launch.get("effects.dock-app-response.height"), None);
        assert_eq!(
            launch.get("effects.dock-app-response.timeout"),
            Some(Value::Number(10.0))
        );

        let sources = Sources {
            theme: None,
            effects: None,
        };
        let inactive = surface_style(Slice::Dock, &sources, &surface_id());
        for token in tokens {
            assert!(inactive.get(token.id).is_none(), "{}", token.id);
        }
    }

    /// With `Dock magnification`/`Dock focus follow`/`Dock organic drag` (now Dock
    /// organic motion for the first and the last, Dock app response for the second) active at
    /// their manifest defaults, the Dock slice's `dock.motion.*` tokens must resolve to exactly
    /// the values `DOCK_MAGNIFICATION_DEFAULTS`/`DOCK_FOCUS_FOLLOW_DEFAULTS`/
    /// `DOCK_ORGANIC_DRAG_DEFAULTS` document (theme-independent: none of these 3 Effects' `[values]`
    /// reference a Theme token, only their own parameters and literal constants, so one Theme —
    /// `None` here — is enough to cover every case this golden's other themes would add).
    #[test]
    fn dock_motion_effects_resolve_the_same_values_as_before_3d() {
        let dock_tokens = Slice::Dock.tokens();

        let magnification =
            effect_style(Slice::Dock, None, dock_tokens, DOCK_MAGNIFICATION_DEFAULTS);
        assert_eq!(
            magnification.get("dock.motion.wave.scale"),
            Some(Value::Number(2.0))
        );
        assert_eq!(
            magnification.get("dock.motion.wave.range"),
            Some(Value::Length(100.0))
        );

        let focus_follow = effect_style(Slice::Dock, None, dock_tokens, DOCK_FOCUS_FOLLOW_DEFAULTS);
        assert_eq!(
            focus_follow.get("dock.motion.focus-slide.duration"),
            Some(Value::Duration(350.0))
        );
        assert!(focus_follow.get("dock.motion.focus-slide.easing").is_some());
        // The "Hide when focused" percentage: the Dock reads it (`consumers = ["dock"]`).
        assert_eq!(
            focus_follow.get("dock.motion.focus-slide.hide-open-indicator-at-percent"),
            Some(Value::Number(86.0))
        );
        assert_eq!(
            focus_follow.get("dock.motion.focus-stretch.force"),
            Some(Value::Number(0.025))
        );
        assert_eq!(
            focus_follow.get("dock.motion.focus-stretch.max"),
            Some(Value::Number(5.5))
        );
        assert_eq!(
            focus_follow.get("dock.motion.focus-stretch.inertia"),
            Some(Value::Number(0.62))
        );
        assert_eq!(
            focus_follow.get("dock.motion.focus-squash.force"),
            Some(Value::Number(0.0035))
        );
        assert_eq!(
            focus_follow.get("dock.motion.focus-squash.min"),
            Some(Value::Number(0.4))
        );
        // `dock.motion.focus-stretch.easing` is an orphaned registry id (`consumers = []`, no
        // renderer reads it) — GPUI's own dock.rs hardcodes ease-in-out directly, per the id's own
        // description; it still gets a `[values]` entry for schema completeness, but `Slice::Dock`
        // never resolves it.
        assert!(
            focus_follow
                .get("dock.motion.focus-stretch.easing")
                .is_none()
        );

        let organic_drag = effect_style(Slice::Dock, None, dock_tokens, DOCK_ORGANIC_DRAG_DEFAULTS);
        assert_eq!(
            organic_drag.get("dock.motion.drag.organic-enabled"),
            Some(Value::Number(1.0))
        );
        assert_eq!(
            organic_drag.get("dock.motion.drag.lift"),
            Some(Value::Number(2.0))
        );
        assert_eq!(
            organic_drag.get("dock.motion.drag.rise"),
            Some(Value::Length(12.0))
        );
        assert_eq!(
            organic_drag.get("dock.motion.drag.spring"),
            Some(Value::Number(0.18))
        );
        assert_eq!(
            organic_drag.get("dock.motion.drag.damp"),
            Some(Value::Number(0.8))
        );
        assert_eq!(
            organic_drag.get("dock.motion.drag.tilt"),
            Some(Value::Number(0.7))
        );
        assert_eq!(
            organic_drag.get("dock.motion.drag.tilt-max"),
            Some(Value::Number(20.0))
        );
        assert_eq!(
            organic_drag.get("dock.motion.drag.relax.duration"),
            Some(Value::Duration(160.0))
        );
        assert!(organic_drag.get("dock.motion.drag.relax.easing").is_some());
        assert_eq!(
            organic_drag.get("dock.motion.drag.pop.duration"),
            Some(Value::Duration(340.0))
        );
        assert!(organic_drag.get("dock.motion.drag.pop.easing").is_some());
    }

    /// With `Dock organic motion` active at its manifest defaults, the Dock slice resolves its two
    /// choices as typed animations (the ones the GPUI host reads); without it none is present.
    #[test]
    fn the_dock_organic_motion_effect_resolves_its_choices_and_is_absent_otherwise() {
        let tokens = loof_style::dock::organic_motion();
        assert!(!tokens.is_empty());
        let style = effect_style(Slice::Dock, None, tokens, DOCK_ORGANIC_MOTION_DEFAULTS);
        assert_eq!(
            style.get("effects.dock-organic-motion.magnification"),
            Some(Value::MagnificationAnimation(
                loof_style::MagnificationAnimation::Wave
            ))
        );
        assert_eq!(
            style.get("effects.dock-organic-motion.drag"),
            Some(Value::DragAnimation(loof_style::DragAnimation::Organic))
        );
        let sources = Sources {
            theme: None,
            effects: None,
        };
        let inactive = surface_style(Slice::Dock, &sources, &surface_id());
        for token in tokens {
            assert!(inactive.get(token.id).is_none(), "{}", token.id);
        }
    }

    /// The chip text (`modules.common.chip.text.color`) follows the Bar's text color
    /// (`bar.composed.text`) instead of `palette.text.default`. No shipped Theme may change: the
    /// chip text of the base and of every module type, resolved now, is the one resolved with the
    /// former default put back under the Theme's own values. The goldens above cover six of the
    /// eleven Themes only (`BORN_AFTER_THE_GOLDENS`); this covers all of them, and Starter.
    #[test]
    fn every_shipped_theme_keeps_the_chip_text_it_had_before_the_bar_text_color() {
        const BASE: &str = "modules.common.chip.text.color";
        let registry = Registry;
        let ids: Vec<String> = std::iter::once(BASE.to_owned())
            .chain(
                registry
                    .param(BASE)
                    .expect(BASE)
                    .types
                    .iter()
                    .map(|module_type| format!("modules.{module_type}.chip.text.color")),
            )
            .collect();
        let mut cases: Vec<(&str, BTreeMap<String, String>)> = vec![("starter", BTreeMap::new())];
        // Red was born after the change: its Bar has a text of its own, and its chips follow it.
        for (id, overrides) in
            crate::themes::bundled_theme_overrides().filter(|(id, _)| *id != "red")
        {
            cases.push((id, theme_values(overrides)));
        }
        assert_eq!(cases.len(), 11, "Starter and the shipped Themes but Red");
        let chip_text = |theme: &BTreeMap<String, String>| {
            let sources = Sources {
                theme: Some(theme),
                effects: None,
            };
            let bar = surface_style(Slice::Bar, &sources, &surface_id());
            ids.iter()
                .map(|id| (id.clone(), bar.get(id)))
                .collect::<Vec<_>>()
        };
        let mut failures = Vec::new();
        for (theme_id, theme) in &cases {
            let mut before = theme.clone();
            before
                .entry(BASE.to_owned())
                .or_insert_with(|| "{palette.text.default}".to_owned());
            let (now, was) = (chip_text(theme), chip_text(&before));
            println!(
                "{theme_id}: {BASE} = {:?} (before {:?})",
                now[0].1, was[0].1
            );
            for ((id, now), (_, was)) in now.iter().zip(&was) {
                assert!(now.is_some(), "{theme_id}: {id} resolves");
                if now != was {
                    failures.push(format!("{theme_id}: {id} = {now:?}, before {was:?}"));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The popups have an ink of their own (`surfaces.<surface>.composed.*`) that follows the
    /// palette by default. No shipped Theme may change: under Starter and every shipped Theme, each
    /// surface's text, muted text and accent are the palette's text, muted text and
    /// `palette.primary.500` the host drew before, resolved in the same style.
    #[test]
    fn every_shipped_theme_keeps_the_ink_of_its_popups() {
        let mut cases: Vec<(&str, BTreeMap<String, String>)> = vec![("starter", BTreeMap::new())];
        for (id, overrides) in crate::themes::bundled_theme_overrides() {
            cases.push((id, theme_values(overrides)));
        }
        assert_eq!(cases.len(), 12, "Starter and the eleven shipped Themes");
        let mut failures = Vec::new();
        for (theme_id, theme) in &cases {
            let sources = Sources {
                theme: Some(theme),
                effects: None,
            };
            let popup = surface_style(Slice::Popup, &sources, &surface_id());
            for (ink, palette) in [
                ("text", "palette.semantic.text"),
                ("muted-text", "palette.semantic.text-muted"),
                ("accent", "palette.primary.500"),
            ] {
                let was = popup.get(palette);
                assert!(was.is_some(), "{theme_id}: {palette} resolves");
                for surface in ["flyout", "panel", "overlay"] {
                    let id = format!("surfaces.{surface}.composed.{ink}");
                    let now = popup.get(&id);
                    if now != was {
                        failures.push(format!("{theme_id}: {id} = {now:?}, {palette} = {was:?}"));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }
}
