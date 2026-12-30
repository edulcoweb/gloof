//! Derives the slices and the base layer from `loof-registry`:
//! no more hand-written `TOKENS` lists. `consumers` says which slice reads a param; `kind`
//! (+ `value_type` for closed enums) says which `loof-style` `Kind` it becomes — the table is
//! documented on `loof_registry::Kind`. The optional Effects (`effects.<id>.*`) are never part of
//! the ambient base layer: their registry default only applies through the CSS emitted by the
//! Effect itself (see `effect_tokens`).
//!
//! The layers' CSS text remains unchanged (`--xxx` names, `var()`, `calc()`): only the *output*
//! (`Style`) is indexed by id. A param without a CSS alias (one of the 29 tokens specific
//! to an object, e.g. `bar.modules.separator.width`) uses its id as its internal name — never
//! reparsed as CSS text, only as a matching key in a `Declaration`.

use std::collections::HashSet;
use std::sync::OnceLock;

use loof_registry::{Param, Registry};

use crate::resolve::{Declaration, Layer, Origin, Token};
use crate::value::Kind;

/// `loof_registry::Kind` (+ `value_type` for closed enums) → `loof_style::Kind` — the table
/// documented on `loof_registry::Kind`. `None` for a param that `loof-style` cannot represent yet
/// (`font`/`weight`/`text`, or an `enum` without a closed `value_type`: easings/presets remain raw
/// CSS text, read through their own dedicated `Kind` when there is one).
pub fn kind_of(param: &Param) -> Option<Kind> {
    use loof_registry::Kind as R;
    Some(match param.kind {
        R::Color => match param.value_type {
            // A colour that may also be the word `auto`.
            Some("auto-color") => Kind::AutoColor,
            _ => Kind::Color,
        },
        R::Length => Kind::Length,
        // Percent and Bool have no `Kind` of their own on the loof-style side: a percentage remains
        // a bare number (the unit is a Settings display); a bool is `0`/`1` (see the
        // following).
        R::Number | R::Percent | R::Bool => Kind::Number,
        R::Duration => Kind::Duration,
        R::Easing => Kind::Easing,
        R::Material => Kind::Material,
        R::Shadow => Kind::Shadow,
        R::Border => Kind::Border,
        // A set of patterns, decoded whole.
        R::Set => match param.value_type {
            Some("glass-motion-pattern") => Kind::GlassMotionPattern,
            _ => return None,
        },
        R::Enum => match param.value_type {
            Some("glass-motion-target") => Kind::GlassMotionTarget,
            Some("popup-motion") => Kind::PopupMotion,
            Some("popup-origin") => Kind::PopupOrigin,
            Some("popup-easing") => Kind::PopupEasing,
            Some("dock-extent") => Kind::DockExtent,
            Some("dock-liquid") => Kind::DockLiquid,
            Some("unpin-animation") => Kind::UnpinAnimation,
            Some("ungroup-animation") => Kind::UngroupAnimation,
            Some("launch-animation") => Kind::LaunchAnimation,
            Some("focus-animation") => Kind::FocusAnimation,
            Some("close-animation") => Kind::CloseAnimation,
            Some("attention-animation") => Kind::AttentionAnimation,
            Some("follow-animation") => Kind::FollowAnimation,
            Some("magnification-animation") => Kind::MagnificationAnimation,
            Some("drag-animation") => Kind::DragAnimation,
            Some("icon-pack") => Kind::IconPack,
            _ => return None,
        },
        R::Text => match param.value_type {
            Some("icon-key") => Kind::IconKey,
            _ => return None,
        },
        R::Font | R::Weight => return None,
        // `document = "config"` only — never read by `loof-style`, which only
        // resolves `theme`/`effect` params.
        R::Integer | R::String | R::StringList | R::StringMap | R::ModuleList | R::PinnedList => {
            return None;
        }
    })
}

/// Strips a qualified alias's tranche prefix (`bar.css:--bg` → `--bg`, the former names of the
/// CSS grammar): `registry_layer` builds one combined layer per tranche at a time, so by the time
/// a name is looked up there, it is already scoped to that one tranche — the qualifier carries no
/// further information.
fn css_name(alias: &'static str) -> &'static str {
    alias.rsplit(':').next().unwrap_or(alias)
}

/// Internal name of a param in the CSS layers: its main CSS alias (unqualified), or its id (never
/// reparsed as CSS text) if it has none. Safe to use as `Token.name`/`Declaration.name` (pure
/// string comparison); never as text embedded in a `var(...)` (an id contains dots, unparseable —
/// see `parseable_alias`).
fn own_name(param: &Param) -> &'static str {
    param
        .aliases
        .first()
        .map(|a| css_name(a))
        .unwrap_or(param.id)
}

/// Like `own_name`, but panicking if `param` has no CSS alias: reserved for the text substituted
/// into a `var(...)` (`substitute_aliases`), which will be reparsed by the CSS evaluator. An id
/// with dots would break the tokenization there; should never happen (a param without an alias is a
/// terminal token, never the target of another param's `{...}` alias).
fn parseable_alias(param: &Param) -> &'static str {
    match param.aliases.first() {
        Some(alias) => css_name(alias),
        None => panic!(
            "loof-style: `{}` is referenced by a `{{...}}` alias but has no CSS name \
             (aliases=[]) — its id contains dots, which cannot be parsed inside a var(...)",
            param.id
        ),
    }
}

/// Looks a param up by id and builds its `Token` (panics if undeclared, or if its kind isn't a
/// `loof_style::Kind` — see `token_of`/`kind_of`). For small composite helpers (`glass`, `popup`)
/// that assemble a handful of specific ids rather than a whole `consumers`-derived slice.
pub(crate) fn token_by_id(id: &str) -> Token {
    let param = Registry
        .param(id)
        .unwrap_or_else(|| panic!("loof-style: id not found in the registry: `{id}`"));
    token_of(param)
}

/// The eight tokens of an icon treatment and its adaptive contrast, in the order read by
/// `loof-gpui-host::icon_filter`: `icons` names the treatment's node (`bar.modules.tray.icons`),
/// `adaptive` the switch of its contrast (`bar.modules.tray.adaptive-icon-contrast.enabled`).
pub(crate) fn icon_treatment(icons: &str, adaptive: &str) -> [Token; 8] {
    [
        token_by_id(&format!("{icons}.enabled")),
        token_by_id(&format!("{icons}.tint-color")),
        token_by_id(&format!("{icons}.tint")),
        token_by_id(&format!("{icons}.saturation")),
        token_by_id(&format!("{icons}.brightness")),
        token_by_id(&format!("{icons}.contrast")),
        token_by_id(&format!("{icons}.grayscale")),
        token_by_id(adaptive),
    ]
}

pub(crate) fn token_of(param: &'static Param) -> Token {
    let kind = kind_of(param).unwrap_or_else(|| {
        panic!(
            "loof-style: param `{}` is consumed (consumers={:?}) but its kind {:?}/value_type {:?} \
             has no loof_style::Kind (table in loof_registry::Kind)",
            param.id, param.consumers, param.kind, param.value_type
        )
    });
    Token {
        id: param.id,
        name: own_name(param),
        kind,
    }
}

/// Rewrites every `{other.id}` embedded in `default` into a `var()` reference to `other`'s primary
/// CSS alias, so the existing CSS-flavoured evaluator resolves registry inheritance exactly like a
/// hand-written `var()` reference — no change to `eval.rs`/`css.rs`. Two shapes occur in the
/// registry: a bare alias (`"{modules.separator.width}"`, needs wrapping into a new `var(...)`) and
/// one already the first argument of a `var()` call (`"var({palette.primary.500}, #hex)"`, needs
/// only the bare name — wrapping again would nest `var(var(...))`, which `eval.rs` rejects).
fn substitute_aliases(default: &str, registry: &Registry) -> String {
    let mut out = String::with_capacity(default.len());
    let mut rest = default;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            // Unclosed brace: the registry is invalid (already rejected by build.rs), we copy the
            // rest as is rather than panicking on a partial text.
            out.push_str(&rest[start..]);
            return out;
        };
        let target_id = &after[..end];
        let target = registry.param(target_id).unwrap_or_else(|| {
            panic!("loof-style: alias `{{{target_id}}}` not found in the registry")
        });
        let name = parseable_alias(target);
        if out.trim_end().ends_with("var(") {
            out.push_str(name);
        } else {
            out.push_str("var(");
            out.push_str(name);
            out.push(')');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The same rewrite as [`substitute_aliases`], for a value a *document* carries (a Theme or a
/// layer): `{palette.plane.bg}` is the canonical reference a Theme value holds (what the editor
/// reads as « ↖ Palette · Background »), and the evaluator only knows `var(--bg)`. A document is user data,
/// so nothing here panics: a reference to an id the registry does not declare, or to a param with no CSS
/// name (an id with dots cannot be parsed inside a `var()`), is left as written and fails evaluation like
/// any other unreadable value — the declaration falls back to the layer below, and the issue is reported.
pub fn substitute_value_refs(raw: &str) -> String {
    if !raw.contains('{') {
        return raw.to_owned();
    }
    let registry = Registry;
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let target_id = &after[..end];
        match registry
            .param(target_id)
            .and_then(|param| param.aliases.first())
            .map(|alias| css_name(alias))
        {
            Some(name) => {
                if out.trim_end().ends_with("var(") {
                    out.push_str(name);
                } else {
                    out.push_str("var(");
                    out.push_str(name);
                    out.push(')');
                }
            }
            None => {
                out.push('{');
                out.push_str(target_id);
                out.push('}');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn registry_declaration(param: &Param, registry: &Registry) -> Declaration {
    Declaration {
        name: own_name(param).to_owned(),
        raw: substitute_aliases(param.default, registry),
    }
}

/// The `Origin::Registry` base layer for `tokens`: each token's own registry default, plus every
/// param it transitively depends on through a `{id}` alias (needed for the substituted `var()` to
/// resolve within this single layer) — computed once via the same `{id}` scan as
/// `Registry::is_reachable`. Effect-owned params (`effects.<id>.*`) are always excluded, even when
/// reachable: their default only applies through the Effect's own emitted CSS, never as an ambient
/// baseline (see `effect_tokens`, and `loof-core`'s optional-Effect handling).
///
/// Also always includes every `palette.*`/`shape.*` foundation param, whether or not `tokens`
/// transitively reaches it: a Theme override is free-form CSS text (not itself a registry default),
/// so it can reference any foundation name directly (`--border`, `--radius`, `--primary-300`…) —
/// exactly what the old, single, universally-shared `STARTER_THEME_CSS` layer always provided to
/// every slice. Without this, a Theme override referencing an untouched foundation name would see
/// "missing reference" and fall back past it, silently losing the override.
pub fn registry_layer(tokens: &[Token]) -> Layer {
    let registry = Registry;
    let mut seen: HashSet<&str> = HashSet::new();
    let mut declarations = Vec::new();
    let mut queue: Vec<&str> = tokens
        .iter()
        .map(|t| t.id)
        .chain(registry.params().iter().filter_map(|p| {
            (p.id.starts_with("palette.") || p.id.starts_with("shape.")).then_some(p.id)
        }))
        .collect();
    while let Some(id) = queue.pop() {
        if id.starts_with("effects.") || !seen.insert(id) {
            continue;
        }
        let Some(param) = registry.param(id) else {
            continue;
        };
        declarations.push(registry_declaration(param, &registry));
        for reference in loof_registry::alias_refs(param.default) {
            queue.push(reference);
        }
    }
    Layer {
        origin: Origin::Registry,
        declarations,
    }
}

/// Resolves `tokens` against their own registry defaults alone (`registry_layer(tokens)`, no
/// Theme/Effect layer) — the `Style` a surface starts from before its first `ToUi::Style`, and
/// what `loof-gpui-host`'s `impl Default for Theme` is built from.
pub fn defaults(tokens: &[Token]) -> crate::resolve::Style {
    crate::resolve::resolve(tokens, &[registry_layer(tokens)])
}

/// Every declared param whose `consumers` contains `slice`, excluding Effect-owned params
/// (`effects.<id>.*` — see `effect_tokens`). Cached once per slice name.
fn slice_tokens(slice: &'static str, cache: &'static OnceLock<Vec<Token>>) -> &'static [Token] {
    cache.get_or_init(|| {
        Registry
            .params()
            .iter()
            .filter(|p| p.consumers.contains(&slice) && !p.id.starts_with("effects."))
            .map(token_of)
            .collect()
    })
}

/// Every param under `effects.<prefix>.` — an optional Effect's own tokens, absent from `Style`
/// unless the Effect is active and its CSS layer declares them (see `registry_layer`, which never
/// includes them in the ambient base).
fn effect_tokens(prefix: &'static str, cache: &'static OnceLock<Vec<Token>>) -> &'static [Token] {
    cache.get_or_init(|| {
        Registry
            .params()
            .iter()
            // The switches the core alone reads (`enabled`, `bar`, `dock`) are no tokens.
            .filter(|p| p.id.starts_with(prefix) && p.consumers != ["effects"])
            .map(token_of)
            .collect()
    })
}

macro_rules! slice_fn {
    ($(#[$meta:meta])* $name:ident, $slice:literal) => {
        $(#[$meta])*
        pub fn $name() -> &'static [Token] {
            static CACHE: OnceLock<Vec<Token>> = OnceLock::new();
            slice_tokens($slice, &CACHE)
        }
    };
}

macro_rules! effect_fn {
    ($(#[$meta:meta])* $name:ident, $prefix:literal) => {
        $(#[$meta])*
        pub fn $name() -> &'static [Token] {
            static CACHE: OnceLock<Vec<Token>> = OnceLock::new();
            effect_tokens($prefix, &CACHE)
        }
    };
}

slice_fn!(
    /// Tokens of the Bar slice (`consumers` contains `"bar"`).
    bar_tokens,
    "bar"
);
slice_fn!(
    /// Tokens of the Dock slice (`consumers` contains `"dock"`).
    dock_tokens,
    "dock"
);
slice_fn!(
    /// Tokens of the Popup slice — Flyout/Panel/Overlay (`consumers` contains `"popup"`).
    popup_tokens,
    "popup"
);
slice_fn!(
    /// Tokens of the optical glass shared by Bar/Dock/Popup (`consumers` contains `"material"`).
    material_tokens,
    "material"
);

effect_fn!(
    /// Optional tokens of the `gloof-systray-organic-drag` Effect (`effects.systray-drag.*`).
    systray_drag_tokens,
    "effects.systray-drag."
);
effect_fn!(
    /// Optional tokens of the Effect `gloof-dock-app-response` (`effects.dock-app-response.*`),
    /// Unpin and Ungroup (once the Effect `gloof-dock-unpin`) and Attention (once the Effect
    /// `gloof-dock-attention`) included.
    dock_app_response_tokens,
    "effects.dock-app-response."
);

effect_fn!(
    /// Optional tokens of the Effect `gloof-dock-organic-motion` (`effects.dock-organic-motion.*`):
    /// the wave of the Dock icons under the pointer and the way they move when dragged (once the
    /// Effects `gloof-dock-magnification` and `gloof-dock-organic-drag`).
    dock_organic_motion_tokens,
    "effects.dock-organic-motion."
);

effect_fn!(
    /// Optional tokens of the Effect `gloof-surface-motion` (`effects.surface-motion.*`): how the
    /// popup surfaces (Flyout, Panel, Overlay) enter and leave.
    surface_motion_tokens,
    "effects.surface-motion."
);

effect_fn!(
    /// Optional tokens of the Effect `gloof-weather` (`effects.weather.*`): the switches and
    /// settings of its Wind, Rain and Lightning, which a Bar, a Dock and the popups read, and the
    /// popups it applies to.
    weather_tokens,
    "effects.weather."
);

/// Optional tokens of the Effect `gloof-liquid` that a popup surface reads (`effects.liquid.*`
/// whose `consumers` contains `"popup"`): the liquid body of Flyouts, Panels and Overlays.
/// The Dock reads the Effect through `dock.motion.liquid.*`, not these.
pub fn liquid_popup_tokens() -> &'static [Token] {
    static CACHE: OnceLock<Vec<Token>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Registry
            .params()
            .iter()
            .filter(|p| p.id.starts_with("effects.liquid.") && p.consumers.contains(&"popup"))
            .map(token_of)
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Value;

    #[test]
    fn every_derived_slice_only_reads_declared_consumers() {
        for (tokens, slice) in [
            (bar_tokens(), "bar"),
            (dock_tokens(), "dock"),
            (popup_tokens(), "popup"),
            (material_tokens(), "material"),
        ] {
            assert!(!tokens.is_empty(), "slice `{slice}` is empty");
            let registry = Registry;
            for token in tokens {
                let param = registry.param(token.id).unwrap_or_else(|| {
                    panic!("`{}` (slice `{slice}`) missing from the registry", token.id)
                });
                assert!(
                    param.consumers.contains(&slice),
                    "`{}` in slice `{slice}` but consumers={:?}",
                    token.id,
                    param.consumers
                );
                assert!(!param.id.starts_with("effects."));
            }
        }
    }

    #[test]
    fn effect_tokens_are_never_in_the_registry_base_layer() {
        for tokens in [
            systray_drag_tokens(),
            dock_app_response_tokens(),
            dock_organic_motion_tokens(),
            surface_motion_tokens(),
            liquid_popup_tokens(),
            weather_tokens(),
        ] {
            assert!(!tokens.is_empty());
            let layer = registry_layer(tokens);
            for token in tokens {
                assert!(
                    !layer.declarations.iter().any(|d| d.name == token.name),
                    "`{}` must not appear in the registry base layer",
                    token.id
                );
            }
        }
    }

    /// Sets `common` (id -> raw value) in a Theme layer, named the way the core does it (main CSS
    /// alias), then resolves the slice.
    fn resolve_with_theme(tokens: &[Token], theme: &[(&str, &str)]) -> crate::resolve::Style {
        let registry = Registry;
        let declarations = theme
            .iter()
            .map(|(id, raw)| Declaration {
                name: own_name(registry.param(id).expect("registry id")).to_owned(),
                raw: (*raw).to_owned(),
            })
            .collect();
        let layers = [
            registry_layer(tokens),
            Layer {
                origin: Origin::Theme,
                declarations,
            },
        ];
        crate::resolve(tokens, &layers)
    }

    #[test]
    fn a_module_free_icon_is_checked_against_the_catalogues_and_ignored_when_invalid() {
        use crate::icons::{IconKey, IconPack};
        // A module both objects draw (Volume, Date & time) has its icon varied by object:
        // the Bar reads its own variation, which follows the Theme's value of the module.
        let free = |style: &crate::resolve::Style, module: &str| {
            let object = if matches!(module, "vol" | "datetime") {
                "bar."
            } else {
                ""
            };
            style.get(&format!("{object}modules.{module}.icon"))
        };
        // Nothing set: no free icon, the module follows its pack.
        let style = resolve_with_theme(bar_tokens(), &[]);
        for module in [
            "cpu",
            "ram",
            "disk",
            "net",
            "vol",
            "notifications",
            "datetime",
        ] {
            assert_eq!(free(&style, module), Some(Value::IconKey(None)), "{module}");
        }
        // A key of a catalogue is kept, with the pack and the icon it names.
        let style = resolve_with_theme(
            bar_tokens(),
            &[
                ("modules.net.icon", "phosphor:wifi-high"),
                ("modules.net.icon.pack", "lucide"),
            ],
        );
        let key = IconKey::parse("phosphor:wifi-high").expect("a Phosphor icon");
        assert_eq!(key.pack, IconPack::Phosphor);
        assert_eq!(free(&style, "net"), Some(Value::IconKey(Some(key))));
        assert_eq!(key.text().as_deref(), Some("phosphor:wifi-high"));
        assert!(key.svg().expect("its svg").contains("currentColor"));
        // The pack the module also names is untouched.
        assert_eq!(
            style.get("modules.net.icon.pack"),
            Some(Value::IconPack(IconPack::Lucide))
        );
        // An unknown pack, gloof (it has no catalogue), an unknown icon, a malformed name: ignored,
        // reported, and the module is back on its pack.
        for bad in [
            "bogus:wifi",
            "gloof:wifi",
            "lucide:no-such-icon-at-all",
            "lucide:Wi Fi",
            "wifi",
        ] {
            let style = resolve_with_theme(bar_tokens(), &[("modules.cpu.icon", bad)]);
            assert_eq!(free(&style, "cpu"), Some(Value::IconKey(None)), "{bad}");
            assert!(
                style
                    .issues
                    .iter()
                    .any(|issue| issue.token.contains("icon") && issue.message.contains("icon")),
                "{bad}: {:#?}",
                style.issues
            );
        }
        // The key is text as written: spaces around it and quotes do not matter.
        let style = resolve_with_theme(bar_tokens(), &[("modules.cpu.icon", " \"lucide:cpu\" ")]);
        assert!(matches!(free(&style, "cpu"), Some(Value::IconKey(Some(_)))));
        // A module both objects draw: the Bar's variation follows the module's value, keeps
        // its own when it has one, and is left unresolved (and reported) by an invalid module value.
        let style = resolve_with_theme(bar_tokens(), &[("modules.vol.icon", "lucide:cpu")]);
        assert!(matches!(free(&style, "vol"), Some(Value::IconKey(Some(_)))));
        let style = resolve_with_theme(
            bar_tokens(),
            &[
                ("modules.vol.icon", "lucide:cpu"),
                ("bar.modules.vol.icon", "phosphor:wifi-high"),
            ],
        );
        let own = IconKey::parse("phosphor:wifi-high").expect("a Phosphor icon");
        assert_eq!(free(&style, "vol"), Some(Value::IconKey(Some(own))));
        let style = resolve_with_theme(bar_tokens(), &[("modules.vol.icon", "bogus:wifi")]);
        assert_eq!(free(&style, "vol"), None);
        assert!(
            style
                .issues
                .iter()
                .any(|issue| issue.token == "bar.modules.vol.icon")
        );
    }

    #[test]
    fn a_module_icon_pack_inherits_the_foundation_and_can_be_set_apart() {
        use crate::icons::IconPack;
        let modules = [
            "cpu",
            "ram",
            "disk",
            "net",
            "vol",
            "notifications",
            "media",
            "weather",
        ];
        // The modules both objects draw have their pack varied by object: the Bar reads its
        // own variation, which follows the Theme's value of the module.
        let pack_of = |style: &crate::resolve::Style, module: &str| {
            let object = if matches!(module, "vol" | "media" | "weather") {
                "bar."
            } else {
                ""
            };
            style.get(&format!("{object}modules.{module}.icon.pack"))
        };
        // Nothing set: every module draws gloof's own glyphs.
        let style = resolve_with_theme(bar_tokens(), &[]);
        for module in modules {
            assert_eq!(
                pack_of(&style, module),
                Some(Value::IconPack(IconPack::Gloof)),
                "{module}"
            );
        }
        // The foundation moves every module that does not choose.
        let style = resolve_with_theme(bar_tokens(), &[("icons.pack", "lucide")]);
        for module in modules {
            assert_eq!(
                pack_of(&style, module),
                Some(Value::IconPack(IconPack::Lucide)),
                "{module}"
            );
        }
        // A module that sets its own pack keeps it; the others still follow.
        let style = resolve_with_theme(
            bar_tokens(),
            &[
                ("icons.pack", "lucide"),
                ("modules.net.icon.pack", "phosphor"),
            ],
        );
        assert_eq!(
            pack_of(&style, "net"),
            Some(Value::IconPack(IconPack::Phosphor))
        );
        assert_eq!(
            pack_of(&style, "cpu"),
            Some(Value::IconPack(IconPack::Lucide))
        );
        // A pack name that does not exist is refused: the module goes back to the foundation.
        let style = resolve_with_theme(
            bar_tokens(),
            &[("icons.pack", "fluent"), ("modules.cpu.icon.pack", "bogus")],
        );
        assert_eq!(
            pack_of(&style, "cpu"),
            Some(Value::IconPack(IconPack::Fluent))
        );
        // The Bar's variation of a module both objects draw follows the module's pack, and
        // an invalid module value leaves it unresolved, which the host reads as "no choice".
        let style = resolve_with_theme(bar_tokens(), &[("modules.vol.icon.pack", "phosphor")]);
        assert_eq!(
            pack_of(&style, "vol"),
            Some(Value::IconPack(IconPack::Phosphor))
        );
        let style = resolve_with_theme(
            bar_tokens(),
            &[
                ("modules.vol.icon.pack", "phosphor"),
                ("bar.modules.vol.icon.pack", "lucide"),
            ],
        );
        assert_eq!(
            pack_of(&style, "vol"),
            Some(Value::IconPack(IconPack::Lucide))
        );
        let style = resolve_with_theme(bar_tokens(), &[("modules.vol.icon.pack", "bogus")]);
        assert_eq!(pack_of(&style, "vol"), None);
    }

    #[test]
    fn a_module_icon_color_is_auto_until_it_is_set_and_follows_all_modules() {
        use crate::value::Rgba;
        let color = |style: &crate::resolve::Style, module: &str| {
            style.get(&format!("modules.{module}.icon-color"))
        };
        let green = Rgba::new(
            0x47 as f32 / 255.,
            0xc7 as f32 / 255.,
            0x8a as f32 / 255.,
            1.,
        );
        let modules = ["start", "system-menu", "cpu", "net", "vol", "notifications"];
        // Nothing set: every module is on auto, which is today's look.
        let style = resolve_with_theme(bar_tokens(), &[]);
        assert_eq!(
            style.get("modules.common.icon-color"),
            Some(Value::AutoColor(None))
        );
        for module in modules {
            assert_eq!(
                color(&style, module),
                Some(Value::AutoColor(None)),
                "{module}"
            );
        }
        // All modules sets a colour: every module that does not choose follows it.
        let style = resolve_with_theme(bar_tokens(), &[("modules.common.icon-color", "#47c78a")]);
        for module in modules {
            assert_eq!(
                color(&style, module),
                Some(Value::AutoColor(Some(green))),
                "{module}"
            );
        }
        // A module that sets its own colour keeps it, auto included; the others still follow.
        let style = resolve_with_theme(
            bar_tokens(),
            &[
                ("modules.common.icon-color", "#47c78a"),
                ("modules.net.icon-color", "auto"),
                ("modules.cpu.icon-color", "#ff0000"),
            ],
        );
        assert_eq!(color(&style, "net"), Some(Value::AutoColor(None)));
        assert_eq!(
            color(&style, "cpu"),
            Some(Value::AutoColor(Some(Rgba::new(1., 0., 0., 1.))))
        );
        assert_eq!(color(&style, "vol"), Some(Value::AutoColor(Some(green))));
        // The Dock reads the same family.
        let style = resolve_with_theme(
            crate::dock::tokens(),
            &[("modules.start.icon-color", "#47c78a")],
        );
        assert!(matches!(
            color(&style, "start"),
            Some(Value::AutoColor(Some(_)))
        ));
        assert_eq!(color(&style, "system-menu"), Some(Value::AutoColor(None)));
        // Anything but a colour or `auto` is refused and the module is back on auto.
        let style = resolve_with_theme(bar_tokens(), &[("modules.vol.icon-color", "loud")]);
        assert_eq!(color(&style, "vol"), Some(Value::AutoColor(None)));
        assert!(
            style
                .issues
                .iter()
                .any(|issue| issue.token.contains("icon-color"))
        );
    }

    /// Every app icon of an object follows the object's treatment; a module that has its own
    /// (its variations pointed at its root) keeps it, and the object no longer reaches it.
    #[test]
    fn an_app_icon_follows_its_object_until_its_module_has_its_own() {
        let fields = [
            ("enabled", "1", Value::Number(1.)),
            ("tint", "73", Value::Number(73.)),
            ("saturation", "41", Value::Number(41.)),
            ("brightness", "133", Value::Number(133.)),
            ("contrast", "77", Value::Number(77.)),
            ("grayscale", "35", Value::Number(35.)),
        ];
        for (tokens, object, modules) in [
            (
                dock_tokens(),
                "dock",
                &["dock.modules.applications.icons", "dock.modules.tray.icons"][..],
            ),
            (
                bar_tokens(),
                "bar",
                &[
                    "bar.modules.applications.icons",
                    "bar.modules.tray.icons",
                    "modules.active-window.icons",
                ][..],
            ),
        ] {
            let on_object: Vec<(String, &str)> = fields
                .iter()
                .map(|(field, raw, _)| (format!("{object}.app-icons.{field}"), *raw))
                .collect();
            let theme: Vec<(&str, &str)> = on_object
                .iter()
                .map(|(id, raw)| (id.as_str(), *raw))
                .collect();
            let style = resolve_with_theme(tokens, &theme);
            assert!(style.issues.is_empty(), "{:?}", style.issues);
            for module in modules {
                for (field, _, expected) in &fields {
                    let id = format!("{module}.{field}");
                    assert_eq!(style.get(&id), Some(*expected), "{id} follows its object");
                }
            }
            // The Tray has its own: its variation points at its root, which holds its value.
            let mut own = theme.clone();
            own.push(("modules.tray.icons.saturation", "180"));
            let link = format!("{object}.modules.tray.icons.saturation");
            own.push((link.as_str(), "var(--tray-icon-saturation)"));
            let style = resolve_with_theme(tokens, &own);
            assert_eq!(style.get(&link), Some(Value::Number(180.)));
            assert_eq!(
                style.get(&format!("{object}.modules.applications.icons.saturation")),
                Some(Value::Number(41.)),
                "the other modules still follow the {object}"
            );
        }
    }

    /// Chromatic motion follows a set of patterns; the Dock inherits the whole set, and a
    /// single name, as an older Theme writes it, is a set of one.
    #[test]
    fn the_motion_patterns_resolve_as_a_set() {
        use crate::value::{GlassMotionPattern as P, GlassMotionPatterns};
        let theme = [("shell.chromatic-motion.pattern", "orbit,flow,depth")];
        let dock = resolve_with_theme(dock_tokens(), &theme);
        assert!(dock.issues.is_empty(), "{:?}", dock.issues);
        let Some(Value::GlassMotionPattern(set)) =
            dock.get("dock.background.chromatic-motion.pattern")
        else {
            panic!("a set of patterns");
        };
        assert_eq!(
            set,
            GlassMotionPatterns::only(P::Orbit)
                .with(P::Flow)
                .with(P::Depth)
        );
        assert_eq!(set.to_string(), "orbit,flow,depth");
        let single = [("shell.chromatic-motion.pattern", "flicker")];
        let dock = resolve_with_theme(dock_tokens(), &single);
        assert_eq!(
            dock.get("dock.background.chromatic-motion.pattern"),
            Some(Value::GlassMotionPattern(P::Flicker.into()))
        );
    }

    /// Without a Dock override, the Dock reads the Shell's Neon contours and Chromatic
    /// motion (the Dock's own ids default to the Shell's); a Dock override changes the Dock alone, the Bar
    /// keeps reading the Shell's.
    #[test]
    fn the_dock_neon_and_chromatic_motion_inherit_the_shell_until_overridden() {
        let theme = [
            ("shell.neon.enabled", "1"),
            ("shell.neon.intensity", "1.6"),
            ("shell.neon.primary", "#102030"),
            ("shell.chromatic-motion.enabled", "1"),
            ("shell.chromatic-motion.pattern", "flow"),
            ("shell.chromatic-motion.speed", "2"),
        ];
        let dock = resolve_with_theme(dock_tokens(), &theme);
        assert!(dock.issues.is_empty(), "{:?}", dock.issues);
        assert_eq!(
            dock.get("dock.background.neon.enabled"),
            Some(Value::Number(1.))
        );
        assert_eq!(
            dock.get("dock.background.neon.intensity"),
            Some(Value::Number(1.6))
        );
        assert_eq!(
            dock.get("dock.background.neon.primary"),
            Some(Value::Color(crate::value::Rgba::new(
                16. / 255.,
                32. / 255.,
                48. / 255.,
                1.
            )))
        );
        assert_eq!(
            dock.get("dock.background.chromatic-motion.pattern"),
            Some(Value::GlassMotionPattern(
                crate::value::GlassMotionPattern::Flow.into()
            ))
        );
        assert_eq!(
            dock.get("dock.background.chromatic-motion.speed"),
            Some(Value::Number(2.))
        );

        let mut overridden = theme.to_vec();
        overridden.extend([
            ("dock.background.neon.intensity", "0.4"),
            ("dock.background.chromatic-motion.speed", "0.5"),
        ]);
        let dock = resolve_with_theme(dock_tokens(), &overridden);
        assert_eq!(
            dock.get("dock.background.neon.intensity"),
            Some(Value::Number(0.4))
        );
        assert_eq!(
            dock.get("dock.background.chromatic-motion.speed"),
            Some(Value::Number(0.5))
        );
        // What the Dock did not override still follows the Shell.
        assert_eq!(
            dock.get("dock.background.neon.enabled"),
            Some(Value::Number(1.))
        );
        // The Bar reads the Shell's values, untouched by the Dock's override.
        let bar = resolve_with_theme(bar_tokens(), &overridden);
        assert_eq!(bar.get("shell.neon.intensity"), Some(Value::Number(1.6)));
        assert_eq!(
            bar.get("shell.chromatic-motion.speed"),
            Some(Value::Number(2.))
        );
        assert_eq!(bar.get("dock.background.neon.intensity"), None);
    }

    /// The Dock tint, moved to `dock.background.color`, still follows the Shell tint
    /// until it is set, and the composed fill of the material-off Dock reads it with its alpha.
    #[test]
    fn the_dock_tint_follows_the_shell_tint_until_it_is_set() {
        let inherited = resolve_with_theme(dock_tokens(), &[("shell.background.color", "#112233")]);
        assert_eq!(
            inherited.get("dock.background.color"),
            Some(Value::Color(crate::value::Rgba::new(
                17. / 255.,
                34. / 255.,
                51. / 255.,
                1.
            )))
        );
        let own = resolve_with_theme(
            dock_tokens(),
            &[
                ("shell.background.color", "#112233"),
                ("dock.background.color", "#1122331a"),
            ],
        );
        assert_eq!(
            own.get("dock.frame.composed.background")
                .map(|value| match value {
                    Value::Color(color) => (color.a * 100.).round(),
                    _ => -1.,
                }),
            Some(10.)
        );
    }

    /// The one glass setting is the alpha of the Shell tint. `material.opacity` is the default
    /// alpha of `shell.background.color`, and the Bar, the Dock and the four Surfaces inherit that very
    /// colour; a tint written with its own alpha is inherited with it (no other opacity
    /// fades it).
    #[test]
    fn the_shell_tint_alpha_follows_the_material_opacity_down_to_every_surface() {
        let alpha = |style: &crate::resolve::Style, id: &str| match style.get(id) {
            Some(Value::Color(color)) => (color.a * 1000.).round() / 1000.,
            other => panic!("{id}: {other:?}"),
        };
        let tints = [
            (bar_tokens(), "bar.background.color"),
            (dock_tokens(), "dock.background.color"),
            (popup_tokens(), "surfaces.flyout.background.color"),
            (popup_tokens(), "surfaces.panel.background.color"),
            (popup_tokens(), "surfaces.overlay.background.color"),
        ];
        for (theme, expected) in [
            (vec![], 0.72),
            (vec![("material.opacity", "0.5")], 0.5),
            (
                vec![(
                    "shell.background.color",
                    "color-mix(in srgb, {palette.plane.surface} 30%, transparent)",
                )],
                0.3,
            ),
            (vec![("shell.background.color", "#112233")], 1.0),
        ] {
            for (tokens, id) in tints {
                let canonical: Vec<(&str, String)> = theme
                    .iter()
                    .map(|(id, raw)| (*id, substitute_value_refs(raw)))
                    .collect();
                let canonical: Vec<(&str, &str)> = canonical
                    .iter()
                    .map(|(id, raw)| (*id, raw.as_str()))
                    .collect();
                let style = resolve_with_theme(tokens, &canonical);
                assert!(style.issues.is_empty(), "{:#?}", style.issues);
                assert_eq!(alpha(&style, id), expected, "{id} with {theme:?}");
            }
        }
    }

    /// A colour written as a token and a linked alpha reads the opacity it names, in a registry
    /// default as in a Theme value.
    #[test]
    fn a_linked_alpha_reads_the_opacity_it_names() {
        let items_border = substitute_value_refs(
            "color-mix(in srgb, {palette.primary.200} calc({material.shadow-opacity} * 100%), transparent)",
        );
        let style = resolve_with_theme(
            dock_tokens(),
            &[
                ("material.border.opacity", "0.4"),
                ("material.shadow-opacity", "0.6"),
                ("dock.items.border.color", items_border.as_str()),
            ],
        );
        assert!(style.issues.is_empty(), "{:#?}", style.issues);
        let alpha = |id: &str| match style.get(id) {
            Some(Value::Color(color)) => (color.a * 1000.).round() / 1000.,
            other => panic!("{id}: {other:?}"),
        };
        // Theme value: the primary at another opacity than the registry default (0.18).
        assert_eq!(alpha("dock.items.border.color"), 0.6);
        // The Dock shadow is black at the shadow opacity, and the composed shadow reads it.
        match style.get("dock.frame.composed.shadow") {
            Some(Value::Shadow(shadow)) => assert_eq!((shadow.color.a * 1000.).round(), 600.),
            other => panic!("{other:?}"),
        }
        match style.get("dock.frame.border.color") {
            // Registry default: the primary at the border opacity.
            Some(Value::Color(color)) => assert_eq!((color.a * 1000.).round(), 400.),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn registry_layer_resolves_without_issues() {
        for tokens in [bar_tokens(), dock_tokens(), popup_tokens()] {
            let layer = registry_layer(tokens);
            let style = crate::resolve(tokens, &[layer]);
            assert!(style.issues.is_empty(), "{:#?}", style.issues);
            let missing: Vec<&str> = tokens
                .iter()
                .map(|t| t.id)
                .filter(|id| !style.values.contains_key(*id))
                .collect();
            assert!(missing.is_empty(), "tokens without a value: {missing:?}");
        }
    }

    #[test]
    fn a_value_reference_reads_as_the_var_of_its_css_name() {
        assert_eq!(substitute_value_refs("{palette.plane.bg}"), "var(--bg)");
        assert_eq!(
            substitute_value_refs(
                "color-mix(in srgb, var({palette.primary.500}) 40%, transparent)"
            ),
            "color-mix(in srgb, var(--primary-500) 40%, transparent)"
        );
        assert_eq!(
            substitute_value_refs("var({palette.primary.500}, #b853ca)"),
            "var(--primary-500, #b853ca)"
        );
        assert_eq!(substitute_value_refs("#112233"), "#112233");
        // A document is user data: an unknown reference, or one without a CSS name, stays as is
        // (and the evaluation discards it) instead of making the resolution fail.
        assert_eq!(substitute_value_refs("{no.such.id}"), "{no.such.id}");
        assert_eq!(substitute_value_refs("{unclosed"), "{unclosed");
    }

    #[test]
    fn a_canonical_reference_resolves_like_the_var_it_replaces() {
        let theme = |values: &[(&str, &str)]| {
            let canonical: Vec<(&str, String)> = values
                .iter()
                .map(|(id, raw)| (*id, substitute_value_refs(raw)))
                .collect();
            let canonical: Vec<(&str, &str)> = canonical
                .iter()
                .map(|(id, raw)| (*id, raw.as_str()))
                .collect();
            resolve_with_theme(dock_tokens(), &canonical)
        };
        let legacy = resolve_with_theme(
            dock_tokens(),
            &[
                ("dock.background.color", "var(--primary-300)"),
                ("dock.items.gap", "var(--radius-sm)"),
                ("dock.items.shadow.color", "var(--bg)"),
            ],
        );
        let canonical = theme(&[
            ("dock.background.color", "{palette.primary.300}"),
            ("dock.items.gap", "{shape.radius-sm}"),
            ("dock.items.shadow.color", "{palette.plane.bg}"),
        ]);
        assert!(canonical.issues.is_empty(), "{:#?}", canonical.issues);
        for id in [
            "dock.background.color",
            "dock.items.gap",
            "dock.items.shadow.color",
        ] {
            assert!(canonical.get(id).is_some(), "{id}");
            assert_eq!(canonical.get(id), legacy.get(id), "{id}");
        }
    }
}
