//! Optional tokens of the `gloof-systray-organic-drag` Effect (`effects.systray-drag.*`): absent as
//! long as the Effect is inactive, they are resolved in addition to
//! the Bar and Dock slices (see `loof-core::style::Slice`).

use crate::resolve::Token;

pub fn drag() -> &'static [Token] {
    crate::derive::systray_drag_tokens()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Origin, css, resolve};

    #[test]
    fn the_effect_defaults_resolve_every_drag_token() {
        // Layer emitted by the core for the active Effect, with the manifest's default values
        // (`crates/loof-core/assets/effects/gloof-systray-organic-drag/effect.toml`).
        let effect = ":root {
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
        }
        @keyframes gloof-systray-drag-lift { from { opacity: .5 } to { opacity: 1 } }";
        let layer = crate::Layer {
            origin: Origin::Effect,
            declarations: css::extract(effect, &[":root"]).declarations,
        };
        let tokens = drag();
        let style = resolve(tokens, &[layer]);
        assert!(style.issues.is_empty(), "{:?}", style.issues);
        assert_eq!(style.values.len(), tokens.len());
        // Without the Effect, no token is resolved.
        assert!(resolve(tokens, &[]).values.is_empty());
    }
}
