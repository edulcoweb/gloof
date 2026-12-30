//! The page of the Effect Dock app response (`gloof-dock-app-response`): how its parameters are
//! grouped, and the animated previews of the choices of that Effect.
//!
//! # Grouping
//!
//! The Effect answers seven situations, each with a choice that may be None: Launch, Focus, Close,
//! Unpin, Ungroup and Attention, which animate an icon, and Focus follow, which glides the
//! indicator of focus. The page is grouped by situation ([`blocks`]): Launch
//! with the `timeout` that belongs to it alone (only when the icon answers at all), Focus, Close,
//! Unpin, Ungroup, Attention with the colour, the period and the glow radius of its own (what it
//! draws that the colour tints, only when it animates, the radius for a Glow alone), Focus follow with
//! the seven settings of its glide (only when it slides: it was the Effect Dock focus follow, whose
//! settings keep their names under the `follow_` prefix), then All situations: the
//! Intensity and the Duration shared by the situations (the Duration is not Attention's: it has its
//! period), the Color of whatever is tinted (only when an animation chosen tints something), and the
//! Particles and the Spread of what flies off an Unpin or an Ungroup (only for the animations that
//! have some), each shown once, with a line that says they only apply to some animations. A setting
//! that does not apply to the variant chosen is not shown (dependencies appear only
//! when active). Dock unpin, once an Effect of its own, is not a page any more: its situations are
//! two of these; neither is Dock attention glow, whose halo is the default Attention.
//!
//! # Previews
//!
//! Every choice of animation is shown by a card whose preview plays the very poses the Dock draws,
//! from `loof_style::motion`, at the numbers and the colour set on the page: one Dock icon, and
//! nothing around it (no neighbour, no focus indicator, no open-window dot:
//! [`super::mini_dock`]). The card is a preview and a name, with a tag on the default one: the
//! animation is seen, not described, and the cards of a situation fit one row at the default
//! Settings window (the test `the_cards_of_every_situation_fit_one_row_at_the_default_window`). The
//! cards of Unpin and Ungroup have a taller
//! preview ([`Previews::height`]): their particles leave the place of the icon. A `None` choice
//! animates nothing: its card is a fixed preview. Reduced motion shows the final state of the
//! situation instead ([`super::mini_dock::Scene::end`]), which for Attention is a steady mark.
//!
//! The reading rule (hover, selection, three plays for the visit, reduced motion) is the kit's:
//! [`loof_gpui_kit::preview_cards`].

use gpui::{AnyElement, App, Rgba, Window};
use loof_gpui_kit::color::{color_of, parse_color};
use loof_gpui_kit::playback::Playhead;
use loof_gpui_kit::preview_cards::{
    PREVIEW_HEIGHT, PreviewCards, PreviewChoice, TALL_PREVIEW_HEIGHT,
};
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_settings_model::SettingsModel;
use loof_settings_model::effect_tokens::{TokenChoice, is_theme_bound};
use loof_settings_model::effects::{
    Assignment, EffectInfo, ParamSpec, css_var_token, theme_token_of,
};
use loof_style::motion;
use loof_style::{
    AttentionAnimation, CloseAnimation, FocusAnimation, LaunchAnimation, UngroupAnimation,
    UnpinAnimation,
};
use serde_json::Value;

use super::mini_dock::{Anim, Frame, Scene, Tuning, mini};

/// The identifier of the Effect.
pub const EFFECT: &str = "gloof-dock-app-response";

/// The registry id of the parameter `name` of the Effect.
fn registry_id(name: &str) -> String {
    format!("effects.dock-app-response.{name}")
}

// ---------------------------------------------------------------------------------------------
// Grouping
// ---------------------------------------------------------------------------------------------

/// One group of the page: the setting that leads it, then the ones that depend on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// A heading, for the group of the settings common to every situation.
    pub title: Option<&'static str>,
    /// One line under that heading.
    pub help: Option<&'static str>,
    /// The parameters, by name: the first leads, the others are dependents (or, in the common
    /// group, siblings).
    pub params: Vec<&'static str>,
    /// Do the parameters after the first depend on it (they are indented under it)?
    pub dependents: bool,
    /// The first parameter is a switch and the others apply only while it is on: they are shown
    /// under it, indented, and only then (not for a block of `dependents`).
    pub switched: bool,
    /// What the Effect applies to (`Applies to` and its list) leads this group, before its
    /// settings: the group is the one of the Docks (Liquid). Only for an Effect that also has
    /// popups.
    pub scope: bool,
}

/// The parameters this layout knows. Any other parameter of the Effect (a later version of its
/// manifest) is shown after the groups, as in any Effect.
pub const KNOWN: [&str; 23] = [
    "launch",
    "focus",
    "close",
    "unpin",
    "ungroup",
    "attention",
    "intensity",
    "duration",
    "color",
    "timeout",
    "particles",
    "spread",
    "attention-color",
    "attention-period",
    "attention-glow",
    "follow",
    "follow_duration_ms",
    "follow_hide_open_indicator_at_percent",
    "follow_stretch_force",
    "follow_stretch_limit",
    "follow_inertia",
    "follow_arrival_impact",
    "follow_minimum_arrival_scale",
];

/// The seven settings of the glide of the indicator of focus, in the order of the page: what the
/// Effect Dock focus follow had, under the prefix of its situation.
pub const FOLLOW_SETTINGS: [&str; 7] = [
    "follow_duration_ms",
    "follow_hide_open_indicator_at_percent",
    "follow_stretch_force",
    "follow_stretch_limit",
    "follow_inertia",
    "follow_arrival_impact",
    "follow_minimum_arrival_scale",
];

/// The parameters that lead a group: the choice of the animation of each situation, in the order of
/// the page.
pub const SITUATIONS: [&str; 6] = ["launch", "focus", "close", "unpin", "ungroup", "attention"];

/// The line under the title of the group of the common settings: what the scale, the pace and the
/// colour are shared by, and what Particles and Spread apply to.
pub const COMMON_HELP: &str = "Scale, pace and colour shared by the situations. Particles and Spread only apply to Poof, Burn, Zap, Pop, Swirl, Shatter, Dislock and Burst.";

/// The animation chosen in each situation, by value (`bounce`, `press`, `none`…): what decides which
/// settings the page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choices<'a> {
    pub launch: &'a str,
    pub focus: &'a str,
    pub close: &'a str,
    pub unpin: &'a str,
    pub ungroup: &'a str,
    pub attention: &'a str,
    /// Whether the focus indicator glides (`slide`) or jumps (`none`).
    pub follow: &'a str,
}

/// [`Choices`] that own their values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedChoices {
    pub launch: String,
    pub focus: String,
    pub close: String,
    pub unpin: String,
    pub ungroup: String,
    pub attention: String,
    pub follow: String,
}

impl OwnedChoices {
    /// The choices of `value`, which reads the one made for a situation (`launch`, `focus`…).
    pub fn read(value: impl Fn(&str) -> String) -> Self {
        Self {
            launch: value("launch"),
            focus: value("focus"),
            close: value("close"),
            unpin: value("unpin"),
            ungroup: value("ungroup"),
            attention: value("attention"),
            follow: value("follow"),
        }
    }

    pub fn as_choices(&self) -> Choices<'_> {
        Choices {
            launch: &self.launch,
            focus: &self.focus,
            close: &self.close,
            unpin: &self.unpin,
            ungroup: &self.ungroup,
            attention: &self.attention,
            follow: &self.follow,
        }
    }
}

/// The variants of Launch that draw something the Effect's `color` tints.
fn launch_tints(launch: &str) -> bool {
    matches!(launch, "pulse" | "ripple" | "orbit")
}

/// The variants of Unpin that draw something the Effect's `color` tints (the flames of Burn keep
/// their own colours, a Fade draws nothing but the icon).
fn unpin_tints(unpin: &str) -> bool {
    matches!(unpin, "poof" | "zap" | "pop" | "swirl" | "shatter")
}

/// The variants of Ungroup that draw something the Effect's `color` tints.
fn ungroup_tints(ungroup: &str) -> bool {
    matches!(ungroup, "dislock" | "burst" | "zap")
}

/// The variants of Attention that draw something the attention colour tints: the halo, the ring, the
/// dot.
fn attention_tints(attention: &str) -> bool {
    matches!(attention, "glow" | "ring" | "dot")
}

/// The variants of Attention the intensity scales: the swell, the hop, the ring, the shake, the
/// veil (not the halo, not the dot).
fn attention_scales(attention: &str) -> bool {
    matches!(
        attention,
        "pulse" | "bounce" | "ring" | "wiggle" | "breathe"
    )
}

/// Does an animation of Unpin or Ungroup scatter particles or spread them (`spread`)? Not a Fade, not
/// None.
fn scatters(choice: &str) -> bool {
    !matches!(choice, "fade" | "none" | "")
}

/// Does an animation of Unpin or Ungroup count its particles (`particles`)? Those that scatter,
/// but a Dislock, which springs the icons of the group apart without any.
fn counts_particles(choice: &str) -> bool {
    scatters(choice) && choice != "dislock"
}

/// The groups of the page for the animations chosen. The settings that do not apply to them are
/// left out.
pub fn blocks(choices: Choices<'_>) -> Vec<Block> {
    let Choices {
        launch,
        focus,
        close,
        unpin,
        ungroup,
        attention,
        follow,
    } = choices;
    let mut launch_params = vec!["launch"];
    if launch != "none" {
        launch_params.push("timeout");
    }
    let alone = |name: &'static str| Block {
        title: None,
        help: None,
        params: vec![name],
        dependents: true,
        switched: false,
        scope: false,
    };
    // Attention carries the colour of the call, the period of its beat and the radius of its halo.
    let mut attention_params = vec!["attention"];
    if attention != "none" {
        if attention_tints(attention) {
            attention_params.push("attention-color");
        }
        attention_params.push("attention-period");
        if attention == "glow" {
            attention_params.push("attention-glow");
        }
    }
    // Focus follow carries the seven settings of its glide, as long as the indicator glides.
    let mut follow_params = vec!["follow"];
    if follow != "none" {
        follow_params.extend(FOLLOW_SETTINGS);
    }
    let mut blocks = vec![
        Block {
            title: None,
            help: None,
            params: launch_params,
            dependents: true,
            switched: false,
            scope: false,
        },
        alone("focus"),
        alone("close"),
        alone("unpin"),
        alone("ungroup"),
        Block {
            title: None,
            help: None,
            params: attention_params,
            dependents: true,
            switched: false,
            scope: false,
        },
        Block {
            title: None,
            help: None,
            params: follow_params,
            dependents: true,
            switched: false,
            scope: false,
        },
    ];
    // With every answer off there is nothing to scale, to slow down or to tint.
    let moves = [launch, focus, close, unpin, ungroup]
        .iter()
        .any(|choice| *choice != "none");
    let mut common = Vec::new();
    if moves || attention_scales(attention) {
        common.push("intensity");
    }
    if moves {
        common.push("duration");
    }
    if launch_tints(launch) || unpin_tints(unpin) || ungroup_tints(ungroup) {
        common.push("color");
    }
    if counts_particles(unpin) || counts_particles(ungroup) {
        common.push("particles");
    }
    if scatters(unpin) || scatters(ungroup) {
        common.push("spread");
    }
    if !common.is_empty() {
        blocks.push(Block {
            title: Some("All situations"),
            help: Some(COMMON_HELP),
            params: common,
            dependents: false,
            switched: false,
            scope: false,
        });
    }
    blocks
}

// ---------------------------------------------------------------------------------------------
// One row of cards
// ---------------------------------------------------------------------------------------------

/// What the page of an Effect leaves of Carve's column of `window` px to a grid of cards: the padding
/// of the page on each side, the indent of the open situation
/// ([`crate::carve::options::effect::SITUATION_INDENT`]) and the gutter of the scroll bar. The cards
/// of a situation wrap into the grid, and must keep a legible one in the narrowest column.
#[cfg(test)]
const PAGE_PADDING: f32 = 28.;
#[cfg(test)]
const SCROLL_GUTTER: f32 = 12.;

/// The width of a grid of cards on the page of an Effect in Carve's column of `window` px.
#[cfg(test)]
fn grid_width(window: f32) -> f32 {
    window - 2. * PAGE_PADDING - crate::carve::options::effect::SITUATION_INDENT - SCROLL_GUTTER
}

/// How many rows the `count` cards of a situation take in Carve's column of `window` px.
#[cfg(test)]
fn card_rows(window: f32, count: usize) -> usize {
    count.div_ceil(loof_gpui_kit::preview_cards::columns_for(
        grid_width(window),
        count,
    ))
}

// ---------------------------------------------------------------------------------------------
// What a preview needs from the page
// ---------------------------------------------------------------------------------------------

/// The animation named by a value of the choice parameter `name` (`launch`, `focus`, `close`,
/// `unpin`, `ungroup` or `attention`).
pub fn anim_of(name: &str, value: &str) -> Option<Anim> {
    let word = Value::String(value.to_owned());
    match name {
        "launch" => serde_json::from_value::<LaunchAnimation>(word)
            .ok()
            .map(Anim::Launch),
        "focus" => serde_json::from_value::<FocusAnimation>(word)
            .ok()
            .map(Anim::Focus),
        "close" => serde_json::from_value::<CloseAnimation>(word)
            .ok()
            .map(Anim::Close),
        "unpin" => serde_json::from_value::<UnpinAnimation>(word)
            .ok()
            .map(Anim::Unpin),
        "ungroup" => serde_json::from_value::<UngroupAnimation>(word)
            .ok()
            .map(Anim::Ungroup),
        "attention" => serde_json::from_value::<AttentionAnimation>(word)
            .ok()
            .map(Anim::Attention),
        _ => None,
    }
}

/// The colour an Effect colour parameter resolves to: the Theme token it follows, else the literal
/// colour written, else the fallback of its default, else `fallback` (the primary-300 of Settings
/// for the colour of the Effect, its primary-200 for the colour of the call).
pub fn resolved_color(value: &Value, choices: &[TokenChoice], fallback: Rgba) -> Rgba {
    let linked = theme_token_of(value).filter(|_| is_theme_bound(value, choices));
    let bound = linked
        .as_deref()
        .and_then(|token| choices.iter().find(|choice| choice.token.name == token))
        .and_then(|choice| color_of(&choice.value));
    let text = value.as_str().unwrap_or_default();
    bound
        .or_else(|| parse_color(text).ok().map(|parsed| parsed.color))
        .or_else(|| {
            css_var_token(text)
                .and_then(|(_, fallback)| fallback)
                .and_then(|fallback| color_of(&fallback))
        })
        .unwrap_or(fallback)
}

/// A number written for a parameter, held in its bounds; the default when it reads as nothing.
fn number(spec: Option<&ParamSpec>, value: &Value, fallback: f32) -> f32 {
    let Some(spec) = spec else {
        return fallback;
    };
    let read = spec
        .numeric_value(value)
        .map_or(fallback, |number| number as f32);
    match (spec.min, spec.max) {
        (Some(min), Some(max)) => read.clamp(min as f32, max as f32),
        _ => read,
    }
}

/// The previews of one choice parameter of an Effect, at one level (the common values or an
/// override): the situation, the tuning the level resolves to, and whether the colour counts.
#[derive(Clone, Debug, PartialEq)]
pub struct Previews {
    /// `launch`, `focus`, `close`, `unpin`, `ungroup` or `attention`.
    pub name: &'static str,
    pub tuning: Tuning,
}

impl Previews {
    /// The previews of `spec` if it is one of the animation choices of Dock app response.
    pub fn of(
        effect: &EffectInfo,
        assignment: &Assignment,
        spec: &ParamSpec,
        surface: Option<&str>,
        model: &SettingsModel,
        t: &Tokens,
    ) -> Option<Self> {
        if effect.id != EFFECT {
            return None;
        }
        let name = *SITUATIONS
            .iter()
            .find(|name| spec.registry_id.as_deref() == Some(registry_id(name).as_str()))?;
        let read = |param: &str| {
            effect
                .param(param)
                .map(|spec| (spec, assignment.value_of(surface, spec)))
        };
        let (intensity_spec, intensity) = read("intensity").unzip();
        let (duration_spec, duration) = read("duration").unzip();
        let (particles_spec, particles) = read("particles").unzip();
        let (spread_spec, spread) = read("spread").unzip();
        let (period_spec, period) = read("attention-period").unzip();
        let (glow_spec, glow) = read("attention-glow").unzip();
        let colour = |param: &str, fallback: Rgba| {
            read(param).map_or(fallback, |(spec, value)| {
                resolved_color(&value, &model.effect_token_choices(spec), fallback)
            })
        };
        let color = colour("color", t.colors.primary_300.to_rgb());
        let attention_color = colour("attention-color", t.colors.primary_200.to_rgb());
        let mut tuning = Tuning::response(
            number(intensity_spec, &intensity.unwrap_or(Value::Null), 1.),
            number(
                duration_spec,
                &duration.unwrap_or(Value::Null),
                motion::REFERENCE_MS,
            ),
            color,
        )
        .attention(
            attention_color,
            number(
                period_spec,
                &period.unwrap_or(Value::Null),
                motion::ATTENTION_PERIOD_MS,
            ),
            number(glow_spec, &glow.unwrap_or(Value::Null), 13.),
        );
        tuning.particles = number(particles_spec, &particles.unwrap_or(Value::Null), 7.)
            .round()
            .max(1.) as u32;
        tuning.spread = number(spread_spec, &spread.unwrap_or(Value::Null), 30.);
        Some(Self { name, tuning })
    }

    /// The height of the preview of these cards, in px: the particles of Unpin and Ungroup leave
    /// the place of an icon, the other situations do not.
    pub fn height(&self) -> f32 {
        if matches!(self.name, "unpin" | "ungroup") {
            TALL_PREVIEW_HEIGHT
        } else {
            PREVIEW_HEIGHT
        }
    }

    /// The scene of each value of the choice, in the order of the manifest (`None`: a value this
    /// version of gloof does not know, shown as a fixed icon).
    pub fn scenes(&self, spec: &ParamSpec) -> Vec<Option<Scene>> {
        spec.choices
            .iter()
            .map(|choice| {
                anim_of(self.name, &choice.value).map(|anim| Scene::new(anim, &self.tuning))
            })
            .collect()
    }

    /// The colour the previews of this situation are tinted with: the call's for Attention.
    fn accent(&self) -> Rgba {
        if self.name == "attention" {
            self.tuning.attention_color
        } else {
            self.tuning.color
        }
    }

    /// A value that changes when what the previews draw changes: the intensity and the duration
    /// (the duration is not Attention's: it has its period), and the colour for the situations that
    /// draw it; for Unpin and Ungroup also the particles and the spread, for Attention the colour of
    /// the call, the period and the radius of the glow.
    pub fn token(&self) -> u64 {
        let tuning = &self.tuning;
        let mix = |token: u64, value: u64| token.wrapping_mul(1_000_003) ^ value;
        let mut token = u64::from(tuning.intensity.to_bits());
        if self.name == "attention" {
            token = mix(token, u64::from(u32::from(tuning.attention_color)));
            token = mix(token, u64::from(tuning.attention_period_ms.to_bits()));
            return mix(token, u64::from(tuning.attention_glow.to_bits()));
        }
        token = mix(token, u64::from(tuning.duration_ms.to_bits()));
        if matches!(self.name, "launch" | "unpin" | "ungroup") {
            token = mix(token, u64::from(u32::from(tuning.color)));
        }
        if matches!(self.name, "unpin" | "ungroup") {
            token = mix(token, u64::from(tuning.particles));
            token = mix(token, u64::from(tuning.spread.to_bits()));
        }
        token
    }

    /// The grid of cards for the choice parameter `spec`: `choices` are its values with their
    /// labels, `selected` the value shown as chosen, `marked` the one that carries the tag `mark`.
    pub fn cards(
        &self,
        id: gpui::ElementId,
        spec: &ParamSpec,
        selected: &str,
        marked: &str,
        mark: &'static str,
        reduced: bool,
    ) -> PreviewCards {
        let scenes = self.scenes(spec);
        let color = self.accent();
        let content_scenes = scenes.clone();
        let anim_of_card = move |index: usize| content_scenes.get(index).copied().flatten();
        let mut cards =
            PreviewCards::new(id, move |index, head, window: &mut Window, cx: &mut App| {
                mini_preview(anim_of_card(index), head, color, window, cx)
            })
            .selected(selected.to_owned())
            .reduced(reduced)
            .preview_height(self.height())
            .replay(self.token());
        for (choice, scene) in spec.choices.iter().zip(&scenes) {
            let mut card = PreviewChoice::new(choice.value.clone(), choice.label.clone());
            if choice.value == marked {
                card = card.note(mark);
            }
            if let Some(scene) = scene {
                card = card.demo(scene.demo_ms().round() as u32);
            }
            cards = cards.choice(card);
        }
        cards
    }
}

/// The content of a card: the icon of `scene` at `head`, or, with no scene (a value this version
/// does not know), the icon at rest.
fn mini_preview(
    scene: Option<Scene>,
    head: Playhead,
    color: Rgba,
    _window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = tokens(cx);
    let tile = scene.map_or(super::mini_dock::Tile::App, |scene| scene.anim.tile());
    let frame = match (scene, head) {
        (Some(scene), Playhead::Playing(elapsed)) => scene.frame(elapsed.as_secs_f32() * 1_000.),
        (Some(scene), Playhead::Reduced) => scene.end(),
        (Some(scene), Playhead::Rest) => scene.still(),
        (None, _) => Frame::default(),
    };
    mini(&frame, tile, color, &t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAUNCHES: [&str; 6] = ["bounce", "pulse", "rise", "ripple", "orbit", "none"];
    const FOCUSES: [&str; 6] = ["press", "pulse", "light-up", "lift", "ripple", "none"];
    const CLOSES: [&str; 6] = [
        "deflate",
        "fade",
        "shrink-to-dot",
        "sink",
        "dissolve",
        "none",
    ];
    const UNPINS: [&str; 8] = [
        "fade", "poof", "burn", "zap", "pop", "swirl", "shatter", "none",
    ];
    const UNGROUPS: [&str; 5] = ["dislock", "burst", "fade", "zap", "none"];
    const ATTENTIONS: [&str; 8] = [
        "glow", "pulse", "bounce", "ring", "wiggle", "breathe", "dot", "none",
    ];

    fn defaults() -> OwnedChoices {
        choices("bounce", "press", "deflate", "poof", "dislock", "glow")
    }

    fn choices(
        launch: &str,
        focus: &str,
        close: &str,
        unpin: &str,
        ungroup: &str,
        attention: &str,
    ) -> OwnedChoices {
        OwnedChoices {
            launch: launch.to_owned(),
            focus: focus.to_owned(),
            close: close.to_owned(),
            unpin: unpin.to_owned(),
            ungroup: ungroup.to_owned(),
            attention: attention.to_owned(),
            follow: "slide".to_owned(),
        }
    }

    /// The defaults but for the unpin and the ungroup.
    fn flying(unpin: &str, ungroup: &str) -> OwnedChoices {
        choices("bounce", "press", "deflate", unpin, ungroup, "glow")
    }

    /// Only Attention answers, with `attention`.
    fn only_attention(attention: &str) -> OwnedChoices {
        choices("none", "none", "none", "none", "none", attention)
    }

    fn names(choices: &OwnedChoices) -> Vec<Vec<&'static str>> {
        blocks(choices.as_choices())
            .into_iter()
            .map(|block| block.params)
            .collect()
    }

    #[test]
    fn the_page_is_grouped_by_situation_with_the_settings_of_the_variant_only() {
        // Launch, Focus, Close, Unpin, Ungroup, Attention (with its own colour, period and glow
        // radius), then All situations: the scale, the pace, the colour of a Pulse, a Poof or a Dislock, and
        // what flies off.
        assert_eq!(
            names(&defaults()),
            [
                vec!["launch", "timeout"],
                vec!["focus"],
                vec!["close"],
                vec!["unpin"],
                vec!["ungroup"],
                vec![
                    "attention",
                    "attention-color",
                    "attention-period",
                    "attention-glow"
                ],
                vec![
                    "follow",
                    "follow_duration_ms",
                    "follow_hide_open_indicator_at_percent",
                    "follow_stretch_force",
                    "follow_stretch_limit",
                    "follow_inertia",
                    "follow_arrival_impact",
                    "follow_minimum_arrival_scale"
                ],
                vec!["intensity", "duration", "color", "particles", "spread"],
            ]
        );
        // No launch animation: nothing to wait for.
        assert_eq!(
            names(&choices(
                "none", "press", "deflate", "poof", "dislock", "glow"
            ))[0],
            ["launch"]
        );
    }

    /// The seven settings of the glide show under the choice while the indicator slides, and are
    /// gone when it jumps; they never count in what All situations shows (it scales and tints the icons).
    #[test]
    fn the_settings_of_the_glide_show_only_while_the_indicator_slides() {
        let follow = |value: &str| {
            let mut choices = defaults();
            choices.follow = value.to_owned();
            let page = blocks(choices.as_choices());
            page.into_iter()
                .find(|block| block.params[0] == "follow")
                .unwrap()
        };
        let sliding = follow("slide");
        assert_eq!(sliding.params.len(), 8);
        assert_eq!(sliding.params[1..], FOLLOW_SETTINGS);
        assert!(sliding.dependents && sliding.title.is_none());
        assert_eq!(follow("none").params, ["follow"]);
        // Nothing of the glide is in the common group, whose scale and colour are the icons'.
        let page = blocks(defaults().as_choices());
        let common = page.last().unwrap();
        assert!(
            FOLLOW_SETTINGS
                .iter()
                .all(|name| !common.params.contains(name))
        );
        // An Effect that only glides the indicator has nothing to scale: no All situations group.
        let only = choices("none", "none", "none", "none", "none", "none");
        assert!(
            blocks(only.as_choices())
                .iter()
                .all(|block| block.title.is_none())
        );
    }

    #[test]
    fn the_settings_of_attention_follow_the_animation_chosen() {
        let attention = |value: &str| {
            names(&choices(
                "bounce", "press", "deflate", "poof", "dislock", value,
            ))[5]
                .clone()
        };
        // The halo, the ring and the dot are tinted by the colour of the call, and a Glow alone has a
        // radius; whatever animates has its period.
        assert_eq!(
            attention("glow"),
            [
                "attention",
                "attention-color",
                "attention-period",
                "attention-glow"
            ]
        );
        for tinted in ["ring", "dot"] {
            assert_eq!(
                attention(tinted),
                ["attention", "attention-color", "attention-period"],
                "{tinted}"
            );
        }
        for untinted in ["pulse", "bounce", "wiggle", "breathe"] {
            assert_eq!(
                attention(untinted),
                ["attention", "attention-period"],
                "{untinted}"
            );
        }
        // None tells nothing: no colour, no period, no radius.
        assert_eq!(attention("none"), ["attention"]);
    }

    #[test]
    fn what_flies_off_is_set_once_in_common_and_only_for_the_animations_that_have_some() {
        let common = |choices: &OwnedChoices| names(choices).pop().unwrap_or_default();
        // Each setting is shown once, in All situations, whichever situation has what flies off.
        for (unpin, ungroup) in [("burn", "burst"), ("burn", "fade"), ("fade", "burst")] {
            let page = names(&flying(unpin, ungroup));
            let all: Vec<&str> = page.iter().flatten().copied().collect();
            for name in ["particles", "spread"] {
                assert_eq!(all.iter().filter(|n| **n == name).count(), 1, "{name}");
            }
            let common = common(&flying(unpin, ungroup));
            assert!(common.contains(&"particles") && common.contains(&"spread"));
        }
        // Neither scatters: no particles, no spread on the page.
        for quiet in [("fade", "none"), ("none", "fade"), ("none", "none")] {
            let page = names(&flying(quiet.0, quiet.1));
            assert!(
                page.iter()
                    .flatten()
                    .all(|name| *name != "particles" && *name != "spread"),
                "{quiet:?}"
            );
        }
        // A Dislock springs the icons of its group apart, with no particles to count: the spread only.
        let dislock = common(&flying("none", "dislock"));
        assert!(dislock.contains(&"spread") && !dislock.contains(&"particles"));
        // An animation that has particles counts them.
        for counting in ["poof", "burn", "zap", "pop", "swirl", "shatter"] {
            assert!(
                common(&flying(counting, "none")).contains(&"particles"),
                "{counting}"
            );
        }
        for counting in ["burst", "zap"] {
            assert!(
                common(&flying("none", counting)).contains(&"particles"),
                "{counting}"
            );
        }
        // The group says where they apply.
        let page = blocks(defaults().as_choices());
        let last = page.last().unwrap();
        assert_eq!(last.title, Some("All situations"));
        let help = last.help.unwrap();
        for animation in [
            "Poof", "Burn", "Zap", "Pop", "Swirl", "Shatter", "Dislock", "Burst",
        ] {
            assert!(help.contains(animation), "{animation}");
        }
        assert!(help.contains("Particles") && help.contains("Spread"));
    }

    #[test]
    fn the_colour_shows_only_when_an_animation_chosen_tints_something() {
        let common = |launch, unpin, ungroup| {
            names(&choices(
                launch, "press", "deflate", unpin, ungroup, "bounce",
            ))
            .pop()
            .unwrap()
        };
        assert!(
            !common("bounce", "fade", "fade").contains(&"color"),
            "a hop, a fade and a fade tint nothing"
        );
        for tinted in ["pulse", "ripple", "orbit"] {
            assert!(
                common(tinted, "fade", "fade").contains(&"color"),
                "{tinted}"
            );
        }
        for tinted in ["poof", "zap", "pop", "swirl", "shatter"] {
            assert!(
                common("none", tinted, "fade").contains(&"color"),
                "{tinted}"
            );
        }
        for tinted in ["dislock", "burst", "zap"] {
            assert!(
                common("none", "fade", tinted).contains(&"color"),
                "{tinted}"
            );
        }
        // The flames of a Burn keep their own colours.
        assert!(!common("none", "burn", "fade").contains(&"color"));
        // The colour of the call is Attention's own: it does not tint through the common one.
        assert!(
            !names(&only_attention("glow"))
                .pop()
                .unwrap()
                .contains(&"color")
        );
    }

    #[test]
    fn scale_and_pace_show_only_while_something_answers() {
        let has = |choices: &OwnedChoices, name: &str| {
            blocks(choices.as_choices())
                .iter()
                .any(|block| block.params.contains(&name))
        };
        let silent = only_attention("none");
        assert!(!has(&silent, "intensity") && !has(&silent, "duration"));
        assert!(
            blocks(silent.as_choices())
                .iter()
                .all(|block| block.title.is_none()),
            "no All situations group at all when there is nothing to set"
        );
        for (index, answering) in [
            choices("bounce", "none", "none", "none", "none", "none"),
            choices("none", "lift", "none", "none", "none", "none"),
            choices("none", "none", "dissolve", "none", "none", "none"),
            choices("none", "none", "none", "poof", "none", "none"),
            choices("none", "none", "none", "none", "burst", "none"),
        ]
        .iter()
        .enumerate()
        {
            assert!(
                has(answering, "intensity") && has(answering, "duration"),
                "{index}"
            );
        }
        // Attention has its period, not the duration; the intensity scales a swell, a hop, a ring, a
        // shake and a veil, not a halo or a dot.
        for scaled in ["pulse", "bounce", "ring", "wiggle", "breathe"] {
            let only = only_attention(scaled);
            assert!(
                has(&only, "intensity") && !has(&only, "duration"),
                "{scaled}"
            );
        }
        for unscaled in ["glow", "dot", "none"] {
            let only = only_attention(unscaled);
            assert!(
                !has(&only, "intensity") && !has(&only, "duration"),
                "{unscaled}"
            );
        }
        let all = blocks(defaults().as_choices());
        assert_eq!(all.last().unwrap().title, Some("All situations"));
        assert!(!all.last().unwrap().dependents, "siblings, not dependents");
    }

    #[test]
    fn every_parameter_of_the_manifest_has_a_place_in_the_layout() {
        let mut seen: Vec<&str> = Vec::new();
        for launch in LAUNCHES {
            for unpin in UNPINS {
                for ungroup in UNGROUPS {
                    for attention in ATTENTIONS {
                        for block in blocks(
                            choices(launch, "press", "deflate", unpin, ungroup, attention)
                                .as_choices(),
                        ) {
                            seen.extend(block.params);
                        }
                    }
                }
            }
        }
        for name in KNOWN {
            assert!(seen.contains(&name), "{name}");
        }
        assert_eq!(KNOWN.len(), 23);
        // The situations lead their groups, in the order of the page, the glide of the focus
        // indicator after the animations of an icon.
        let leaders: Vec<&str> = blocks(defaults().as_choices())
            .iter()
            .filter(|block| block.title.is_none())
            .map(|block| block.params[0])
            .collect();
        assert_eq!(leaders, [&SITUATIONS[..], &["follow"]].concat());
    }

    #[test]
    fn the_values_of_the_choices_name_the_animations_of_the_dock() {
        for (name, values) in [
            ("launch", &LAUNCHES[..]),
            ("focus", &FOCUSES[..]),
            ("close", &CLOSES[..]),
            ("unpin", &UNPINS[..]),
            ("ungroup", &UNGROUPS[..]),
            ("attention", &ATTENTIONS[..]),
        ] {
            for value in values {
                assert!(anim_of(name, value).is_some(), "{name} {value}");
            }
        }
        // None is a choice of every situation.
        for name in ["launch", "focus", "close", "unpin", "ungroup", "attention"] {
            assert!(anim_of(name, "none").unwrap().is_none(), "{name}");
        }
        assert_eq!(
            anim_of("launch", "wobble"),
            None,
            "a value from the future is not drawn"
        );
        assert_eq!(anim_of("size", "press"), None);
        assert_eq!(
            anim_of("unpin", "dislock"),
            None,
            "each choice its own values"
        );
        assert_eq!(anim_of("focus", "orbit"), None, "Orbit is not a focus");
        assert_eq!(anim_of("close", "ripple-in"), None);
        assert_eq!(anim_of("attention", "orbit"), None);
        assert_eq!(anim_of("launch", "dot"), None, "a dot is attention's alone");
    }

    #[test]
    fn the_cards_of_unpin_and_ungroup_have_the_taller_preview() {
        let previews = |name| Previews {
            name,
            tuning: Tuning::response(
                1.,
                600.,
                Rgba {
                    r: 0.,
                    g: 0.,
                    b: 0.,
                    a: 1.,
                },
            ),
        };
        for name in ["unpin", "ungroup"] {
            assert_eq!(previews(name).height(), TALL_PREVIEW_HEIGHT, "{name}");
        }
        for name in ["launch", "focus", "close", "attention"] {
            assert_eq!(previews(name).height(), PREVIEW_HEIGHT, "{name}");
        }
        assert_eq!((PREVIEW_HEIGHT, TALL_PREVIEW_HEIGHT), (68., 92.));
    }

    /// The cards of every situation wrap into two rows at most in Carve's column, at the narrowest
    /// width it takes (its minimum, the 400 px the rows are drawn for, its opening width): never
    /// clipped, never a column of one. Eight cards at most (Unpin, Attention), 68 px each.
    #[test]
    fn the_cards_of_every_situation_wrap_into_two_rows_in_the_column_of_carve() {
        // What the page leaves is made of what the page is made of.
        assert_eq!(PAGE_PADDING, Tokens::fallback().spacing.page_padding);
        let widths = [
            400.,
            crate::frame::COMPACT_MIN.0,
            crate::frame::COMPACT_SIZE.0,
        ];
        assert_eq!(grid_width(400.), 316.);
        // The cards are the values the registry declares for each situation.
        for (name, values) in [
            ("launch", &LAUNCHES[..]),
            ("focus", &FOCUSES[..]),
            ("close", &CLOSES[..]),
            ("unpin", &UNPINS[..]),
            ("ungroup", &UNGROUPS[..]),
            ("attention", &ATTENTIONS[..]),
        ] {
            let declared = loof_registry::Registry
                .param(&registry_id(name))
                .and_then(|param| param.values)
                .unwrap_or_default();
            assert_eq!(declared, values, "{name}: the registry and this page agree");
            let count = declared.len();
            for window in widths {
                let columns = loof_gpui_kit::preview_cards::columns_for(grid_width(window), count);
                assert!(
                    columns >= 4.min(count),
                    "{name} at {window}: {columns} columns"
                );
                assert!(
                    card_rows(window, count) <= 2,
                    "{name}: {count} cards at {window}"
                );
            }
        }
        // Nine would take three rows at 400 px: eight is the most a situation may have.
        assert_eq!(card_rows(400., 8), 2);
        assert_eq!(card_rows(400., 9), 3);
        // A wider column only loosens it.
        assert!(card_rows(crate::frame::COMPACT_SIZE.0, 8) <= card_rows(400., 8));
    }

    #[test]
    fn the_replay_token_changes_with_what_the_previews_draw_only() {
        let previews = |name, intensity, duration_ms, red: f32| Previews {
            name,
            tuning: Tuning::response(
                intensity,
                duration_ms,
                Rgba {
                    r: red,
                    g: 0.53,
                    b: 0.83,
                    a: 1.,
                },
            ),
        };
        let base = previews("launch", 1., 600., 0.5).token();
        assert_ne!(base, previews("launch", 1.5, 600., 0.5).token());
        assert_ne!(base, previews("launch", 1., 900., 0.5).token());
        assert_ne!(
            base,
            previews("launch", 1., 600., 0.9).token(),
            "the colour tints a launch"
        );
        // Focus and Close draw no colour: changing it does not replay them.
        assert_eq!(
            previews("focus", 1., 600., 0.5).token(),
            previews("focus", 1., 600., 0.9).token()
        );
        assert_eq!(
            previews("close", 1., 600., 0.5).token(),
            previews("close", 1., 600., 0.9).token()
        );
        // Unpin and Ungroup draw their colour, their particles and their spread.
        let unpin = |particles: u32, spread: f32, red: f32| {
            let mut previews = previews("unpin", 1., 600., red);
            previews.tuning.particles = particles;
            previews.tuning.spread = spread;
            previews.token()
        };
        assert_ne!(unpin(7, 30., 0.5), unpin(8, 30., 0.5));
        assert_ne!(unpin(7, 30., 0.5), unpin(7, 40., 0.5));
        assert_ne!(unpin(7, 30., 0.5), unpin(7, 30., 0.9));
        // Attention draws its own colour, period and glow radius, and the intensity; the common
        // colour and duration do not replay it.
        let attention =
            |intensity: f32, duration: f32, common: f32, call: f32, period: f32, glow: f32| {
                let mut previews = previews("attention", intensity, duration, common);
                previews.tuning = previews.tuning.attention(
                    Rgba {
                        r: call,
                        g: 0.7,
                        b: 0.8,
                        a: 1.,
                    },
                    period,
                    glow,
                );
                previews.token()
            };
        let base = attention(1., 600., 0.5, 0.8, 1_100., 13.);
        assert_eq!(base, attention(1., 900., 0.9, 0.8, 1_100., 13.));
        assert_ne!(base, attention(1.5, 600., 0.5, 0.8, 1_100., 13.));
        assert_ne!(base, attention(1., 600., 0.5, 0.4, 1_100., 13.));
        assert_ne!(base, attention(1., 600., 0.5, 0.8, 2_000., 13.));
        assert_ne!(base, attention(1., 600., 0.5, 0.8, 1_100., 20.));
    }

    fn bytes(color: Rgba) -> (u8, u8, u8) {
        let byte = |channel: f32| (channel * 255.).round() as u8;
        (byte(color.r), byte(color.g), byte(color.b))
    }

    #[test]
    fn a_colour_resolves_from_its_token_its_literal_or_its_fallback() {
        let t = Tokens::fallback();
        let fallback = t.colors.primary_300.to_rgb();
        let by_default = resolved_color(
            &Value::String("var(--missing, #336699)".into()),
            &[],
            fallback,
        );
        assert_eq!(bytes(by_default), (0x33, 0x66, 0x99));
        let literal = resolved_color(&Value::String("#ff0000".into()), &[], fallback);
        assert_eq!(bytes(literal), (0xff, 0, 0));
        let nothing = resolved_color(&Value::String("not a colour".into()), &[], fallback);
        assert_eq!(nothing, fallback);
        // The colour of the call falls back on primary-200.
        let call = t.colors.primary_200.to_rgb();
        assert_eq!(
            resolved_color(&Value::String("not a colour".into()), &[], call),
            call
        );
        assert_ne!(call, fallback);
    }
}
