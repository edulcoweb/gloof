//! Dock slice: derived from the registry (`consumers` contains
//! `"dock"`) instead of a hand-written `TOKENS` list. The CSS names remain those of the text
//! evaluated by the layers (unchanged); only the output (`Style`) is now indexed by id. The tokens
//! of the optional `gloof-dock-app-response` Effect (Unpin, Ungroup and Attention included) remain
//! apart (`app_response()`, never in `tokens()` nor in the registry's base layer — see
//! `derive::registry_layer`).

use crate::resolve::Token;

/// All the tokens of the Dock slice.
pub fn tokens() -> &'static [Token] {
    crate::derive::dock_tokens()
}

/// Resolution of the registry defaults alone for the Dock slice — before the first `ToUi::Style`.
pub fn defaults() -> crate::resolve::Style {
    crate::derive::defaults(tokens())
}

/// The eight tokens of the treatment and adaptive contrast of the Dock's Applications (ids
/// `dock.modules.applications.icons.*`), in the order read by
/// `loof-gpui-host::icon_filter`. They follow `dock.app-icons.*` until the module has its own.
pub fn application_icon() -> [Token; 8] {
    crate::derive::icon_treatment(
        "dock.modules.applications.icons",
        "dock.modules.applications.adaptive-icon-contrast.enabled",
    )
}

/// The same eight tokens for the Dock's Tray: they follow `dock.app-icons.*` until the Tray
/// has its own.
pub fn tray_icon() -> [Token; 8] {
    crate::derive::icon_treatment(
        "dock.modules.tray.icons",
        "dock.modules.tray.adaptive-icon-contrast.enabled",
    )
}

/// Grain of the capsule's glass.
pub fn glass() -> crate::glass::Glass {
    crate::glass::glass("dock")
}

/// Veil of the the capsule's system material (Acrylic, Thin).
pub fn veil() -> crate::glass::Veil {
    crate::glass::veil("dock")
}

/// Optional tokens of the Effect `gloof-dock-app-response` (its six situations, Unpin, Ungroup and
/// Attention included): absent while the Effect is inactive (see the module doc).
pub fn app_response() -> &'static [Token] {
    crate::derive::dock_app_response_tokens()
}

/// Optional tokens of the Effect `gloof-dock-organic-motion` (its two choices, Magnification and
/// Drag, and their settings): absent while the Effect is inactive.
pub fn organic_motion() -> &'static [Token] {
    crate::derive::dock_organic_motion_tokens()
}

/// Root-scope selectors of the Dock in the current files.
pub const ROOTS: &[&str] = &[":root", "html", ".dock-root", ".dock"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_include_the_application_icon_and_separator_ids() {
        let ids: Vec<&str> = tokens().iter().map(|t| t.id).collect();
        for token in application_icon().into_iter().chain(tray_icon()) {
            assert!(
                ids.contains(&token.id),
                "{} missing from dock::tokens()",
                token.id
            );
        }
        for suffix in ["width", "height", "radius"] {
            let id = format!("dock.modules.separator.{suffix}");
            assert!(
                ids.contains(&id.as_str()),
                "{id} missing from dock::tokens()"
            );
        }
    }

    #[test]
    fn app_response_tokens_are_never_in_tokens() {
        let ids: Vec<&str> = tokens().iter().map(|t| t.id).collect();
        assert!(!app_response().is_empty());
        for token in app_response() {
            assert!(!ids.contains(&token.id));
        }
    }

    /// Vivid Neon gives the Dock's responses the colour of its Neon, a reference out of
    /// the palette. Layered as the core layers a Dock (registry, Theme, Effect), it resolves to the
    /// Theme's Neon.
    #[test]
    fn the_app_response_colour_can_follow_the_shell_neon() {
        let mut tokens = tokens().to_vec();
        tokens.extend(app_response());
        // The core writes the Theme's bare `{shell.neon.primary}` as `var(<its CSS name>)`.
        let colour = crate::derive::substitute_value_refs("{shell.neon.primary}");
        // The Theme writes the Neon under that CSS name.
        let neon = colour
            .trim_start_matches("var(")
            .trim_end_matches(')')
            .to_owned();
        assert!(neon.starts_with("--"), "{neon}");
        let theme = crate::Layer {
            origin: crate::Origin::Theme,
            declarations: vec![crate::Declaration {
                name: neon,
                raw: "#102030".to_owned(),
            }],
        };
        let effect = format!(":root {{ --gloof-effect-dock-app-response-color: {colour}; }}");
        let effect = crate::Layer {
            origin: crate::Origin::Effect,
            declarations: crate::css::extract(&effect, &[":root"]).declarations,
        };
        let layers = [crate::derive::registry_layer(&tokens), theme, effect];
        let style = crate::resolve(&tokens, &layers);
        assert_eq!(
            style.get("effects.dock-app-response.color"),
            Some(crate::Value::Color(crate::value::Rgba::new(
                16. / 255.,
                32. / 255.,
                48. / 255.,
                1.
            )))
        );
    }

    #[test]
    fn the_app_response_effect_defaults_resolve_every_app_response_token() {
        // The layer the core writes for the active Effect, at the manifest defaults
        // (`crates/loof-core/assets/effects/gloof-dock-app-response/effect.toml`).
        let effect = ":root {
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
        let layer = crate::Layer {
            origin: crate::Origin::Effect,
            declarations: crate::css::extract(effect, &[":root"]).declarations,
        };
        let tokens = app_response();
        let style = crate::resolve(tokens, &[layer]);
        assert!(style.issues.is_empty(), "{:?}", style.issues);
        assert_eq!(style.values.len(), tokens.len());
        assert_eq!(
            style.get("effects.dock-app-response.launch"),
            Some(crate::Value::LaunchAnimation(
                crate::LaunchAnimation::Bounce
            ))
        );
        assert_eq!(
            style.get("effects.dock-app-response.focus"),
            Some(crate::Value::FocusAnimation(crate::FocusAnimation::Press))
        );
        assert_eq!(
            style.get("effects.dock-app-response.close"),
            Some(crate::Value::CloseAnimation(crate::CloseAnimation::Deflate))
        );
        assert_eq!(
            style.get("effects.dock-app-response.unpin"),
            Some(crate::Value::UnpinAnimation(crate::UnpinAnimation::Poof))
        );
        assert_eq!(
            style.get("effects.dock-app-response.ungroup"),
            Some(crate::Value::UngroupAnimation(
                crate::UngroupAnimation::Dislock
            ))
        );
        assert_eq!(
            style.get("effects.dock-app-response.attention"),
            Some(crate::Value::AttentionAnimation(
                crate::AttentionAnimation::Glow
            ))
        );
        assert_eq!(
            style.get("effects.dock-app-response.attention-period"),
            Some(crate::Value::Number(1_100.))
        );
        assert_eq!(
            style.get("effects.dock-app-response.attention-glow"),
            Some(crate::Value::Length(13.))
        );
        assert!(
            style
                .get("effects.dock-app-response.attention-color")
                .is_some()
        );
        assert_eq!(
            style.get("effects.dock-app-response.intensity"),
            Some(crate::Value::Number(1.))
        );
        assert_eq!(
            style.get("effects.dock-app-response.particles"),
            Some(crate::Value::Number(7.))
        );
        assert_eq!(
            style.get("effects.dock-app-response.spread"),
            Some(crate::Value::Length(30.))
        );
        assert!(crate::resolve(tokens, &[]).values.is_empty());
    }

    /// Every attention animation is a keyword of the registry, typed as such, None included; a keyword
    /// from the future or from another situation is an issue, not an animation.
    #[test]
    fn the_attention_choice_resolves_every_animation_and_refuses_the_others() {
        use crate::AttentionAnimation::{
            Bounce, Breathe, Dot, Glow, None as Nothing, Pulse, Ring, Wiggle,
        };
        let resolve = |word: &str| {
            let effect = format!(":root {{ --gloof-effect-dock-app-response-attention: {word}; }}");
            let layer = crate::Layer {
                origin: crate::Origin::Effect,
                declarations: crate::css::extract(&effect, &[":root"]).declarations,
            };
            crate::resolve(app_response(), &[layer])
        };
        for (word, animation) in [
            ("glow", Glow),
            ("pulse", Pulse),
            ("bounce", Bounce),
            ("ring", Ring),
            ("wiggle", Wiggle),
            ("breathe", Breathe),
            ("dot", Dot),
            ("none", Nothing),
        ] {
            let style = resolve(word);
            assert!(style.issues.is_empty(), "{word}: {:?}", style.issues);
            assert_eq!(
                style.get("effects.dock-app-response.attention"),
                Some(crate::Value::AttentionAnimation(animation)),
                "{word}"
            );
            // The keyword is the name serde gives, which the Settings page and the manifest share.
            assert_eq!(
                serde_json::to_value(animation).unwrap(),
                serde_json::json!(word)
            );
        }
        for word in ["orbit", "badge-dot", "wobble", "press"] {
            let style = resolve(word);
            assert!(
                !style.issues.is_empty(),
                "{word} is not an attention animation"
            );
            assert!(
                style.get("effects.dock-app-response.attention").is_none(),
                "{word}"
            );
        }
    }
}
