//! An Effect in Carve: a page of the column, on the anatomy of the rows of `Options`.
//!
//! ```text
//! < Dock app response                    [Pick] [⚙] | [-] [x]    the name of the Effect
//! Only main-dock…                                     ⋯     the level, what can be done to it
//! Enabled                                        [ On ]
//! Applies to                         [ All Docks  v ]       (Liquid: at the head of Docks, then
//!                                                           Bars: its own Applies to, then
//!                                                           Popups: Flyouts, Panels, Overlays)
//! > Launch                                       Bounce     a situation: its choice, one open
//! v Attention                                    Glow
//!   [Glow] [Pulse] [Bounce] [Ring] …                        the animated cards of the choice
//!   Period                               [──●── 1100 ms]    what the choice reads
//! Common
//! Intensity                              [──●── 1.00 ]
//! ```
//!
//! The level is the grammar of the Theme: the page writes the Effect for all it reaches,
//! and `Only main-dock`, offered when the page was opened from an instance, says what it costs
//! before the settings go to that instance's override. The controls are those of the Effects page
//! ([`crate::effects::controls`]); what a write does is the Effects draft's.

use gpui::{AnyElement, Context, IntoElement, SharedString, div, prelude::*, px};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::choice_cards::Choice;
use loof_gpui_kit::ellipsis::Ellipsis as _;
use loof_gpui_kit::focus::activatable_row;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::select::Select;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::tokens::Tokens;
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::effects::{
    Assignment, EffectInfo, KindChoice, KindScope, ParamSpec, Scope, ScopeKind, Target,
    presentation_plural,
};
use loof_settings_model::inherit_mark::{GLOOF_DEFAULT, use_value_of};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::row_window::EffectRowParts;
use loof_style::popup_motion::PresentationKind;

use super::effect_part::PartSwitch;
use super::muted_note;
use super::rows::{Row, section};
use crate::app::Shell;
use crate::carve::look::inspector::{action, action_with_icon};
use crate::carve::look::row_view::layout::{GAP, MARK};
use crate::effects::controls::{REDUCED_MOTION, param_line};
use crate::effects::{Block, element_id, grouped_blocks, issues_banner, stored_issues_banner};

/// How far the cards and the dependent settings of an open situation are indented, in px: the
/// grid of its cards is that much narrower than the column.
pub(crate) const SITUATION_INDENT: f32 = 16.;
/// How far the lines that hang from an open situation (`Color`, `Period`) are set in from the labels
/// of the page: one step, no more.
const CHILD_INDENT: f32 = 8.;

/// A part of the page of an Effect that reaches several kinds of objects: its Docks, its Bars, its
/// popups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EffectPart {
    Docks,
    Bars,
    Popups,
}

/// The one part the page of an Effect shows besides its shared settings when an object opened it
/// (design review of 5 Dec: an object lists only what concerns it): a Dock its Docks, a Bar
/// its Bars, the Popups their popups. `None` when it was opened from anywhere else: every part.
fn part_of(opener: &Object, from: Option<&(ObjectKind, String)>) -> Option<EffectPart> {
    match (opener, from) {
        (Object::Popups, _) => Some(EffectPart::Popups),
        (_, Some((ObjectKind::Dock, _))) => Some(EffectPart::Docks),
        (_, Some((ObjectKind::StatusBar, _))) => Some(EffectPart::Bars),
        _ => None,
    }
}

/// The row of the page of the Effect `id` that `Edit` on its line arrives on, from the page
/// `opener`: the switch of that kind of popup from the page of one kind, `Enabled` from
/// anywhere else.
pub(crate) fn effect_page_arrival_key(id: &str, opener: &Selection) -> String {
    match loof_settings_model::theme_editor::look::funnel::popup_kind(opener) {
        Some(kind) => popup_arrival_key(id, kind),
        None => enabled_arrival_key(id),
    }
}

fn popup_arrival_key(id: &str, kind: PresentationKind) -> String {
    format!("effect-page:{id}:popups:{}", kind.name())
}

fn enabled_arrival_key(id: &str) -> String {
    format!("effect-page:{id}:enabled")
}

/// What the page of an Effect has for its Docks: the switch of the Theme for them (an Effect that
/// also plays on the popups), the rows of what it applies to, and whether the page shows them.
struct EffectDocks {
    switch: Option<PartSwitch>,
    rows: Vec<AnyElement>,
    shown: bool,
}

/// The page of an Effect: its banners, its head (`Enabled` first), then the rest.
fn effect_page(
    t: &Tokens,
    banners: Vec<AnyElement>,
    head: Vec<AnyElement>,
    rest: Vec<AnyElement>,
) -> AnyElement {
    div()
        .id("carve-effect")
        .w_full()
        .flex()
        .flex_col()
        .when(!banners.is_empty(), |page| {
            page.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(t.spacing.sm))
                    .pb(px(t.spacing.sm))
                    .children(banners),
            )
        })
        .children(section(t, "opt-effect-head", None, head))
        .children(rest)
        .into_any_element()
}

impl Shell {
    /// Opens the page of an Effect from where Carve stands: the way back leads there, and an instance
    /// is the one `Only …` offers.
    pub(crate) fn carve_open_effect(&mut self, id: &str, cx: &mut Context<Self>) {
        let here = self.carve.selection().clone();
        self.opt_effect_level_from(id, &here);
        self.carve.place.effect_return = Some(here);
        self.look_goto(Selection::new(Object::effect(id)), cx);
    }

    /// The level the settings of the Effect `id` are written at, from where they are set: an
    /// instance that already has its own settings, or any instance for an Effect of the Theme, writes
    /// for itself; any other keeps `Only …`, offered.
    pub(crate) fn opt_effect_level_from(&mut self, id: &str, here: &Selection) {
        let from = match here.object() {
            Object::Instance { kind, name }
            | Object::Module {
                kind,
                instance: name,
                ..
            } => Some((*kind, name.clone())),
            _ => None,
        };
        // An instance that already has its own settings opens on them: they are what it shows.
        let catalog = self.settings.effects_catalog();
        let own = from.as_ref().is_some_and(|(_, name)| {
            catalog.effect(id).is_some_and(|effect| {
                self.settings
                    .effect_assignment(effect)
                    .overrides
                    .contains_key(name)
            })
        });
        // An Effect of the Theme is set for the instance it was opened from: the path
        // decides the level. Any other keeps `Only …`, offered, unless the instance has its own.
        let themed = self.settings.theme_effect_node(id).is_some();
        self.carve.place.effect_only = own || (themed && from.is_some());
        self.carve.place.effect_from = from;
        self.carve.options.effect_open = None;
    }

    /// The instance the settings are written for: `None` for the Effect itself.
    pub(crate) fn opt_effect_surface(&self) -> Option<String> {
        let place = &self.carve.place;
        place
            .effect_from
            .as_ref()
            .filter(|_| place.effect_only)
            .map(|(_, name)| name.clone())
    }

    /// The fixed line of an Effect: its level and its `⋯`.
    pub(crate) fn opt_effect_line(
        &mut self,
        t: &Tokens,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let catalog = self.settings.effects_catalog();
        let effect = catalog.effect(id)?;
        let assignment = self.settings.effect_assignment(effect);
        let from = self.carve.place.effect_from.clone().filter(|(_, name)| {
            catalog
                .effect_surfaces(effect, &assignment)
                .iter()
                .any(|surface| surface.id == *name)
        });
        let only = self.carve.place.effect_only;
        let themed = self.settings.theme_effect_node(id).is_some();
        if themed {
            let line = self.opt_effect_theme_level(t, effect, from.as_ref().filter(|_| only), cx);
            return Some(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .gap(px(t.spacing.sm))
                    .min_h(px(t.spacing.control_height_sm))
                    .px(px(t.spacing.page_padding))
                    .pb(px(t.spacing.sm))
                    .border_b_1()
                    .border_color(t.colors.border_subtle)
                    .child(div().min_w_0().child(line))
                    .into_any_element(),
            );
        }
        let gesture = from.as_ref().map(|(kind, name)| {
            if only {
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text_muted)
                    .child(
                        div()
                            .id("effect-level-here")
                            .flex_none()
                            .child(SharedString::from(format!("Only {name}")))
                            .tooltip(tooltip_text(
                                "Settings you change here stop following this Effect.",
                            )),
                    )
                    .child(div().flex_none().child("\u{b7}"))
                    .child(
                        action(
                            "effect-level-back",
                            &format!("Back to All {}", kind.plural()),
                            t,
                        )
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.carve.place.effect_only = false;
                            cx.notify();
                        })),
                    )
                    .into_any_element()
            } else {
                action("effect-level-only", &format!("Only {name}"), t)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.look.level_prompt = true;
                        cx.notify();
                    }))
                    .into_any_element()
            }
        });
        let prompt = from
            .as_ref()
            .filter(|_| !only && self.look.level_prompt)
            .map(|(_, name)| {
                self.look_prompt_panel(
                    t,
                    format!("Only {name}: settings you change stop following this Effect."),
                    format!("Only {name}"),
                    |shell, cx| {
                        shell.carve.place.effect_only = true;
                        cx.notify();
                    },
                    cx,
                )
            });
        // The level of the page, bordered as the line of faces would be; its `⋯` is in the
        // header, as an object's.
        Some(
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(t.spacing.sm))
                .min_h(px(t.spacing.control_height_sm))
                .px(px(t.spacing.page_padding))
                .pb(px(t.spacing.sm))
                .border_b_1()
                .border_color(t.colors.border_subtle)
                .child(div().min_w_0().children(gesture))
                .children(prompt)
                .into_any_element(),
        )
    }

    /// The items of the `⋯` of an Effect; each takes the next of the `focus` handles, for the arrows.
    pub(super) fn opt_effect_menu(
        &mut self,
        id: &str,
        focus: &[gpui::FocusHandle],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut handles = focus.iter().cloned();
        // At the level of an instance, this forgets the instance's settings, not the Effect's.
        let surface = self.opt_effect_surface();
        // The words say what the press does (owner's review of 5 Dec, wording of B2 on
        // 6 Dec): an instance takes the settings of every object of its kind again; at the Theme,
        // the Effect's own defaults.
        let word = match (&surface, &self.carve.place.effect_from) {
            (Some(_), Some((kind, _))) => {
                use_value_of(&format!("all {}", kind.plural().to_lowercase()))
            }
            _ => use_value_of(GLOOF_DEFAULT),
        };
        let reset = {
            let (entity, id) = (cx.entity(), id.to_owned());
            let button = Button::new("opt-effect-reset", word)
                .ghost()
                .small()
                .icon(Icon::Undo)
                .on_click(move |window, cx| {
                    let (id, surface) = (id.clone(), surface.clone());
                    entity.update(cx, |shell, cx| {
                        shell.opt_menu_gesture(window, cx, |shell, _, cx| {
                            shell.edit_effects(cx, |draft| match &surface {
                                Some(surface) => {
                                    draft.set_override(&id, surface, false);
                                }
                                None => {
                                    draft.reset_effect(&id);
                                }
                            });
                            shell.opt_ui(cx, |ui| ui.menu = false);
                        });
                    });
                });
            match handles.next() {
                Some(handle) => button.focus_handle(handle),
                None => button,
            }
            .into_any_element()
        };
        // The Library is reached from the column: the menu holds only what acts on the Effect here.
        vec![reset]
    }

    /// The page of the Effect `id`.
    pub(crate) fn opt_effect(
        &mut self,
        t: &Tokens,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.settings.effects().is_available() {
            return muted_note(t, "The Effect library could not be opened.");
        }
        let catalog = self.settings.effects_catalog();
        let Some(effect) = catalog.effect(id) else {
            return muted_note(t, "This Effect is no longer installed.");
        };
        let assignment = self.settings.effect_assignment(effect);
        let surface = self.opt_effect_surface();
        let surface = surface.as_deref();
        let entity = cx.entity();
        let issues = self.settings.effects().issues();
        let mut banners: Vec<AnyElement> = Vec::new();
        banners.extend(issues_banner(&issues, Some(id)));
        banners.extend(stored_issues_banner(self, Some(id), &entity));
        // `Enabled` first, an ordinary row with its sign where every row has it (owner's review of
        // 6 Dec).
        let mut head = vec![self.opt_effect_enabled(t, effect, &assignment, surface, cx)];
        let themed = self.settings.theme_effect_node(id).is_some();
        // Off, its settings fold away: an Effect is set while
        // it is seen, so it is turned on first, as the child settings of a switch are. Where it
        // plays on the desktop stays in sight.
        let on = surface
            .and_then(|surface| assignment.overrides.get(surface))
            .and_then(|own| own.enabled)
            .unwrap_or(assignment.enabled);
        if !on {
            let mut rest = Vec::new();
            if themed && surface.is_none() {
                let rows = self.opt_effect_on_desktop(t, effect, &catalog, &assignment, cx);
                rest.extend(
                    (!rows.is_empty())
                        .then(|| {
                            self.opt_effect_part(
                                t,
                                &format!("{id}:desktop"),
                                "On desktop",
                                None,
                                rows,
                                cx,
                            )
                        })
                        .into_iter()
                        .flatten(),
                );
            }
            return effect_page(t, banners, head, rest);
        }
        // An Effect of the Docks and of the popups (Liquid) has a part for its Docks, one for
        // its Bars and one for its popups, each with its switch in its title.
        let mut docks: Vec<AnyElement> = Vec::new();
        let mut docks_switch: Option<PartSwitch> = None;
        let mut bars: Option<AnyElement> = None;
        let mut popups: Option<AnyElement> = None;
        // Weather says every surface it plays on in one part of its own, after its Wind, Rain and
        // Lightning (owner's review of 17 Dec.): the Docks, the Bars, then each kind of popup.
        let mut surfaces: Option<AnyElement> = None;
        if surface.is_none() && themed && id == crate::effects::weather::EFFECT {
            let mut rows: Vec<AnyElement> = Vec::new();
            for kind in [Target::Dock, Target::Bar] {
                let name = if kind == Target::Dock { "dock" } else { "bar" };
                if self.settings.theme_effect_switch(id, name).is_some() {
                    rows.push(self.opt_effect_kind_switch(t, effect, &assignment, kind, cx));
                }
            }
            rows.extend(self.opt_effect_popups(t, effect, &assignment, cx));
            surfaces =
                self.opt_effect_part(t, &format!("{id}:surfaces"), "Surfaces", None, rows, cx);
        } else if surface.is_none() && themed {
            // The switches of the Theme: the Docks, the Bars, the popups. Which
            // instance differs is said by its layer, from its own page.
            let kinds: Vec<Target> = [Target::Dock, Target::Bar]
                .into_iter()
                .filter(|kind| {
                    let name = if *kind == Target::Dock { "dock" } else { "bar" };
                    self.settings.theme_effect_switch(id, name).is_some()
                })
                .collect();
            if effect.pairs_presentations() {
                for kind in kinds {
                    let switch = self.opt_effect_kind_toggle(effect, &assignment, kind, cx);
                    if kind == Target::Dock {
                        docks_switch = Some(switch);
                    } else {
                        bars = self.opt_effect_part(
                            t,
                            &format!("{id}:bars"),
                            "Bars",
                            Some(switch),
                            Vec::new(),
                            cx,
                        );
                    }
                }
                popups = self.opt_effect_popups_part(t, effect, &assignment, cx);
            } else {
                for kind in kinds {
                    head.push(self.opt_effect_kind_switch(t, effect, &assignment, kind, cx));
                }
                if effect.targets_presentations() {
                    head.extend(self.opt_effect_popups(t, effect, &assignment, cx));
                }
            }
        } else if surface.is_none() {
            if effect.chooses_kinds_apart() {
                docks =
                    self.opt_effect_kind_scope(t, effect, &catalog, &assignment, Target::Dock, cx);
                let rows =
                    self.opt_effect_kind_scope(t, effect, &catalog, &assignment, Target::Bar, cx);
                bars = self.opt_effect_part(t, &format!("{id}:bars"), "Bars", None, rows, cx);
            } else {
                let scope = self.opt_effect_scope(t, effect, &catalog, &assignment, cx);
                if effect.pairs_presentations() {
                    docks = scope;
                } else {
                    head.extend(scope);
                }
            }
            if effect.pairs_presentations() {
                popups = self.opt_effect_popups_part(t, effect, &assignment, cx);
            }
        }
        // Opened from an object, the page lists only what concerns it (design review of
        // 5 Dec): the shared settings and its own part, not the parts of the other kinds.
        let part = self
            .carve
            .place
            .effect_return
            .as_ref()
            .and_then(|opener| part_of(opener.object(), self.carve.place.effect_from.as_ref()));
        let shown = |kind: EffectPart| part.is_none_or(|part| part == kind);
        let mut parameters = self.opt_effect_parameters(
            t,
            effect,
            &assignment,
            surface,
            EffectDocks {
                switch: docks_switch,
                rows: docks,
                shown: shown(EffectPart::Docks),
            },
            cx,
        );
        if shown(EffectPart::Bars) {
            parameters.extend(bars);
        }
        if shown(EffectPart::Popups) {
            parameters.extend(popups);
        }
        if part.is_none() {
            parameters.extend(surfaces);
        }
        if themed && surface.is_none() {
            let rows = self.opt_effect_on_desktop(t, effect, &catalog, &assignment, cx);
            parameters.extend(
                (!rows.is_empty())
                    .then(|| {
                        self.opt_effect_part(
                            t,
                            &format!("{id}:desktop"),
                            "On desktop",
                            None,
                            rows,
                            cx,
                        )
                    })
                    .into_iter()
                    .flatten(),
            );
        }
        effect_page(t, banners, head, parameters)
    }

    /// `Effects`, the page of the column: every installed Effect by its name, with its
    /// switch; the name opens its page.
    pub(super) fn opt_effects_page(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        if !self.settings.effects().is_available() {
            return muted_note(t, "The Effect library could not be opened.");
        }
        let c = &t.colors;
        let mut effects = self.settings.effects_catalog().effects.clone();
        effects.sort_by_key(|effect| effect.name.to_lowercase());
        let mut rows: Vec<AnyElement> = Vec::new();
        for effect in effects {
            let assignment = self.settings.effect_assignment(&effect);
            let on = assignment.enabled;
            let entity = cx.entity();
            let open = {
                let (entity, id) = (entity.clone(), effect.id.clone());
                activatable_row(
                    div()
                        .id(SharedString::from(format!(
                            "opt-effects-open-{}",
                            effect.id
                        )))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(t.spacing.md))
                        // As the Library shows it: its scene,
                        // its version, where it plays.
                        .child(crate::library::mini::library_preview(
                            t,
                            &loof_settings_model::catalog::Visual::Effect {
                                targets: effect
                                    .targets
                                    .iter()
                                    .map(|target| target.wire().to_owned())
                                    .collect(),
                            },
                            &effect.id,
                            &effect.name,
                            EFFECTS_PREVIEW,
                            false,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .flex()
                                        .items_baseline()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .ellipsis()
                                                .text_size(px(t.typography.label))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(c.text_strong)
                                                .child(SharedString::from(effect.name.clone())),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .text_size(px(t.typography.caption))
                                                .text_color(c.text_faint)
                                                .child(SharedString::from(format!(
                                                    "v{}",
                                                    effect.version
                                                ))),
                                        ),
                                )
                                .children(effect.description.clone().map(|description| {
                                    div()
                                        .ellipsis()
                                        .text_size(px(t.typography.small))
                                        .text_color(c.text_muted)
                                        .child(SharedString::from(description))
                                }))
                                .child(crate::library::view::tag_chips(t, &effect_tags(&effect))),
                        ),
                    t,
                    move |_, cx| {
                        let id = id.clone();
                        entity.update(cx, |shell, cx| shell.carve_open_effect(&id, cx));
                    },
                )
            };
            let toggle = {
                let id = effect.id.clone();
                Switch::new(element_id(&["list", &effect.id]), on)
                    .compact()
                    .on_toggle(move |on, _, cx| {
                        let id = id.clone();
                        entity.update(cx, |shell, cx| {
                            shell.edit_effects(cx, |edit| {
                                edit.set_effect_enabled(&id, on);
                            });
                        });
                    })
            };
            rows.push(
                div()
                    .id(SharedString::from(format!("opt-effects-{}", effect.id)))
                    .flex()
                    .items_center()
                    .gap(px(t.spacing.md))
                    .px(px(t.spacing.md))
                    .py(px(t.spacing.sm))
                    .border_1()
                    .border_color(c.control_border_rest)
                    .rounded(px(t.radii.md))
                    .bg(c.surface)
                    .child(open)
                    .child(div().flex_none().child(toggle))
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(muted_note(t, "No Effect is installed."));
        }
        div()
            .id("carve-effects")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            .px(px(t.spacing.page_padding))
            .children(rows)
            .into_any_element()
    }

    /// The level of an Effect of the Theme, said by the path it was opened from: `In all
    /// docks` from `Effects`, `In main-dock` from a Dock, with the way up.
    fn opt_effect_theme_level(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        instance: Option<&(ObjectKind, String)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let words = div()
            .flex_none()
            .text_size(px(t.typography.small))
            .text_color(t.colors.text_muted);
        let Some((kind, name)) = instance else {
            return words
                .id("effect-level-all")
                .child(SharedString::from(format!("In {}", all_words(effect))))
                .tooltip(tooltip_text(
                    "These settings are the Theme's. A Dock or a Bar keeps what it changes in its own layer.",
                ))
                .into_any_element();
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                words
                    .id("effect-level-here")
                    .child(SharedString::from(format!("In {name}")))
                    .tooltip(tooltip_text(
                        "What you change here is kept in the layer of this object alone.",
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text_muted)
                    .child("\u{b7}"),
            )
            .child(
                action_with_icon(
                    "effect-level-back",
                    Icon::External,
                    &format!("Open in all {}", kind.plural().to_lowercase()),
                    t,
                )
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.carve.place.effect_only = false;
                    shell.carve.place.effect_from = None;
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    /// `Docks` or `Bars`: where an Effect of the Theme that reaches both plays.
    /// The switch of the Theme for the Docks or the Bars of an Effect.
    fn opt_effect_kind_toggle(
        &mut self,
        effect: &EffectInfo,
        assignment: &Assignment,
        kind: Target,
        cx: &mut Context<Self>,
    ) -> PartSwitch {
        let catalog = self.settings.effects_catalog();
        let on = !matches!(
            assignment.scope.of_kind(kind, &catalog.surfaces),
            KindScope::None
        );
        let (entity, id) = (cx.entity(), effect.id.clone());
        let control = Switch::new(element_id(&["kind", &effect.id, kind.wire()]), on)
            .compact()
            .on_toggle(move |on, _, cx| {
                let id = id.clone();
                entity.update(cx, |shell, cx| {
                    shell.edit_effects(cx, |edit| {
                        edit.set_kind_on(&id, kind, on);
                    });
                });
            })
            .into_any_element();
        PartSwitch {
            mark: None,
            control,
            on,
        }
    }

    /// The part of the popups of an Effect: its switch turns it on or off for every kind
    /// of popup, the switch of each kind is in it.
    fn opt_effect_popups_part(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let on = PresentationKind::ALL
            .into_iter()
            .any(|kind| assignment.applies_to_presentation(kind));
        let (entity, id) = (cx.entity(), effect.id.clone());
        let control = Switch::new(element_id(&["popups", &effect.id]), on)
            .compact()
            .on_toggle(move |on, _, cx| {
                let id = id.clone();
                entity.update(cx, |shell, cx| {
                    shell.edit_effects(cx, |edit| {
                        for kind in PresentationKind::ALL {
                            edit.set_scope_presentation(&id, kind, on);
                        }
                    });
                });
            })
            .into_any_element();
        let rows = self.opt_effect_popups(t, effect, assignment, cx);
        let switch = PartSwitch {
            mark: None,
            control,
            on,
        };
        self.opt_effect_part(
            t,
            &format!("{}:popups", effect.id),
            "Popups",
            Some(switch),
            rows,
            cx,
        )
    }

    fn opt_effect_kind_switch(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        kind: Target,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = if kind == Target::Dock {
            "Docks"
        } else {
            "Bars"
        };
        let toggle = self
            .opt_effect_kind_toggle(effect, assignment, kind, cx)
            .control;
        let mut row = Row::new(
            format!("opt-effect-kind-{}-{}", effect.id, kind.wire()),
            name,
            toggle,
        )
        .inline(true);
        row.name = Some(self.plain_row_target(
            t,
            SharedString::from(format!("rw-effect-kind-{}-{}", effect.id, kind.wire())),
            name,
            format!("{} › Effects", effect.name),
            if kind == Target::Dock {
                "The Effect plays on every Dock; a Dock can turn it off on its own page."
            } else {
                "The Effect plays on every Bar; a Bar can turn it off on its own page."
            },
            cx,
        ));
        row.render(t)
    }

    /// `On desktop`: each object the Effect reaches, what it keeps different, and the way to it.
    /// Empty when none is running: the page then has no such part (owner's recipe of
    /// 10 Dec).
    fn opt_effect_on_desktop(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        catalog: &loof_settings_model::effects::Catalog,
        assignment: &Assignment,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for surface in catalog.eligible_surfaces(effect) {
            let Some(kind) = (match surface.kind {
                Target::Dock => Some(ObjectKind::Dock),
                Target::Bar => Some(ObjectKind::StatusBar),
                _ => None,
            }) else {
                continue;
            };
            let own = assignment.overrides.get(&surface.id);
            let says = match own {
                Some(own) if own.enabled == Some(false) => "Off here".to_owned(),
                Some(own) if !own.parameters.is_empty() => match own.parameters.len() {
                    1 => "1 setting of its own".to_owned(),
                    count => format!("{count} settings of its own"),
                },
                Some(own) if own.enabled == Some(true) => "On here".to_owned(),
                _ => "Follows the Theme".to_owned(),
            };
            let name = surface.id.clone();
            let open = action_with_icon(
                SharedString::from(format!("opt-effect-desktop-open-{name}")),
                Icon::External,
                "Open",
                t,
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.carve.place.effect_from = Some((kind, name.clone()));
                shell.carve.place.effect_only = true;
                cx.notify();
            }));
            let control = div()
                .flex()
                .items_center()
                .gap(px(t.spacing.sm))
                .child(
                    div()
                        .text_size(px(t.typography.small))
                        .text_color(t.colors.text_muted)
                        .child(SharedString::from(says)),
                )
                .child(open)
                .into_any_element();
            rows.push(
                Row::new(
                    format!("opt-effect-desktop-{}-{}", effect.id, surface.id),
                    surface.id.clone(),
                    control,
                )
                .inline(true)
                .render(t),
            );
        }
        rows
    }

    /// `Enabled`: of the Effect, or on the instance of the level.
    fn opt_effect_enabled(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        surface: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let own = surface
            .and_then(|surface| assignment.overrides.get(surface))
            .and_then(|override_| override_.enabled);
        let on = own.unwrap_or(assignment.enabled);
        let (entity, id) = (cx.entity(), effect.id.clone());
        let target = surface.map(str::to_owned);
        let toggle = Switch::new(element_id(&["enabled", &effect.id]), on)
            .compact()
            .on_toggle({
                let (id, target) = (id.clone(), target.clone());
                move |on, _, cx| {
                    let (id, target) = (id.clone(), target.clone());
                    entity.update(cx, |shell, cx| {
                        shell.edit_effects(cx, |draft| match &target {
                            Some(surface) => {
                                draft.set_override(&id, surface, true);
                                draft.set_override_enabled(&id, surface, Some(on));
                            }
                            None => {
                                draft.set_effect_enabled(&id, on);
                            }
                        });
                    });
                }
            })
            .into_any_element();
        let mut row = Row::new(format!("opt-effect-enabled-{id}"), "Enabled", toggle).inline(true);
        row.arrived = self.page_arrival_of(&[enabled_arrival_key(&id)], false);
        let mut parts = EffectRowParts {
            name: "Enabled".to_owned(),
            crumb: format!("{} › Effects", effect.name),
            description: effect.description.clone(),
            surface: target.clone(),
            effect: effect.name.clone(),
            value: if on { "on" } else { "off" }.to_owned(),
            parent_value: if assignment.enabled { "on" } else { "off" }.to_owned(),
            explicit: own.is_some(),
            unsaved: None,
            born_own: false,
        };
        // At the Effect itself the switch has nothing to go back to.
        if target.is_none() {
            parts.explicit = false;
        }
        row.name = Some(
            match self.opt_effect_theme_target(t, &id, "enabled", Some("Enabled"), cx) {
                Some(name) => name,
                None => self.effect_row_target(t, parts, &id, None, target.as_deref(), cx),
            },
        );
        row.render(t)
    }

    /// `Applies to`: a list, the chosen instances under it; for an Effect on the popups, one switch
    /// per kind.
    fn opt_effect_scope(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        catalog: &loof_settings_model::effects::Catalog,
        assignment: &Assignment,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if effect.targets_presentations() && !effect.pairs_presentations() {
            return self.opt_effect_popups(t, effect, assignment, cx);
        }
        let options = effect.scope_options();
        if options.len() < 2 {
            return Vec::new();
        }
        // An Effect that also has the popups may have no Bar nor Dock at all.
        let pairs = effect.pairs_presentations();
        let nowhere = pairs && matches!(&assignment.scope, Scope::Surfaces(ids) if ids.is_empty());
        let selected = assignment.scope.kind();
        let mut choices: Vec<Choice> = options
            .iter()
            .map(|kind| Choice::new(kind.wire(), effect.scope_label(*kind)))
            .collect();
        if pairs {
            choices.push(Choice::new(NO_SURFACE, effect.no_surface_label()));
        }
        let picker = {
            let (entity, id, options) = (cx.entity(), effect.id.clone(), options.clone());
            Select::new(element_id(&["scope", &effect.id]))
                .choices(choices)
                .selected(if nowhere { NO_SURFACE } else { selected.wire() })
                .fill()
                .on_select(move |choice, _, cx| {
                    let id = id.clone();
                    if pairs && choice.as_ref() == NO_SURFACE {
                        entity.update(cx, |shell, cx| {
                            shell.edit_effects(cx, |draft| {
                                draft.set_scope_none(&id);
                            });
                        });
                        return;
                    }
                    let Some(kind) =
                        ScopeKind::from_wire(choice).filter(|kind| options.contains(kind))
                    else {
                        return;
                    };
                    entity.update(cx, |shell, cx| {
                        shell.edit_effects(cx, |draft| {
                            draft.set_scope_kind(&id, kind);
                        });
                    });
                })
                .into_any_element()
        };
        let mut rows = vec![
            Row::new(
                format!("opt-effect-scope-{}", effect.id),
                "Applies to",
                picker,
            )
            .in_column()
            .render(t),
        ];
        if nowhere {
            // The row says it all: no instance to list, nobody to name.
        } else if selected == ScopeKind::Specific {
            let eligible = catalog.eligible_surfaces(effect);
            if eligible.is_empty() {
                rows.push(muted_note(t, "No compatible Bar or Dock is running."));
            }
            for surface in eligible {
                let chosen =
                    matches!(&assignment.scope, Scope::Surfaces(ids) if ids.contains(&surface.id));
                let (entity, id, surface_id) = (cx.entity(), effect.id.clone(), surface.id.clone());
                let toggle =
                    Switch::new(element_id(&["instance", &effect.id, &surface.id]), chosen)
                        .compact()
                        .on_toggle(move |on, _, cx| {
                            let (id, surface_id) = (id.clone(), surface_id.clone());
                            entity.update(cx, |shell, cx| {
                                shell.edit_effects(cx, |draft| {
                                    draft.set_scope_surface(&id, &surface_id, on);
                                });
                            });
                        })
                        .into_any_element();
                rows.push(
                    Row::new(
                        format!("opt-effect-instance-{}-{}", effect.id, surface.id),
                        surface.id.clone(),
                        toggle,
                    )
                    .inline(true)
                    .render(t),
                );
            }
        } else {
            // Specific names its instances in its switches; the other scopes say who receives it.
            rows.push(
                div()
                    .pl(px(MARK + GAP))
                    .child(muted_note(
                        t,
                        &receiving_note(catalog, effect, assignment, pairs),
                    ))
                    .into_any_element(),
            );
        }
        rows
    }

    /// `Applies to` of one kind, Docks or Bars, for an Effect that chooses them apart: the
    /// same list and the same rows for both, but for the noun. Under it, the chosen instances of
    /// that kind (`Specific`), or the ones that receive it (`All`).
    fn opt_effect_kind_scope(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        catalog: &loof_settings_model::effects::Catalog,
        assignment: &Assignment,
        kind: Target,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let reach = assignment.scope.of_kind(kind, &catalog.surfaces);
        let selected = reach.choice();
        let choices: Vec<Choice> = KindChoice::ALL
            .into_iter()
            .map(|choice| Choice::new(choice.wire(), choice.label(kind)))
            .collect();
        let picker = {
            let (entity, id) = (cx.entity(), effect.id.clone());
            Select::new(element_id(&["scope", &effect.id, kind.wire()]))
                .choices(choices)
                .selected(selected.wire())
                .fill()
                .on_select(move |choice, _, cx| {
                    let Some(choice) = KindChoice::from_wire(choice) else {
                        return;
                    };
                    let id = id.clone();
                    entity.update(cx, |shell, cx| {
                        shell.edit_effects(cx, |draft| {
                            draft.set_kind_scope(&id, kind, choice);
                        });
                    });
                })
                .into_any_element()
        };
        let mut rows = vec![
            Row::new(
                format!("opt-effect-scope-{}-{}", effect.id, kind.wire()),
                "Applies to",
                picker,
            )
            .in_column()
            .render(t),
        ];
        let of_kind: Vec<&loof_settings_model::effects::SurfaceInfo> = catalog
            .eligible_surfaces(effect)
            .into_iter()
            .filter(|surface| surface.kind == kind)
            .collect();
        match &reach {
            // The row says it all: no instance to list, nobody to name.
            KindScope::None => {}
            KindScope::Specific(chosen) => {
                for surface in of_kind {
                    let on = chosen.contains(&surface.id);
                    let (entity, id, surface_id) =
                        (cx.entity(), effect.id.clone(), surface.id.clone());
                    let toggle =
                        Switch::new(element_id(&["instance", &effect.id, &surface.id]), on)
                            .compact()
                            .on_toggle(move |on, _, cx| {
                                let (id, surface_id) = (id.clone(), surface_id.clone());
                                entity.update(cx, |shell, cx| {
                                    shell.edit_effects(cx, |draft| {
                                        draft.set_scope_surface(&id, &surface_id, on);
                                    });
                                });
                            })
                            .into_any_element();
                    rows.push(
                        Row::new(
                            format!("opt-effect-instance-{}-{}", effect.id, surface.id),
                            surface.id.clone(),
                            toggle,
                        )
                        .inline(true)
                        .render(t),
                    );
                }
            }
            KindScope::All => {
                let note = if of_kind.is_empty() {
                    format!("No {} is running.", kind_singular(kind))
                } else {
                    of_kind
                        .iter()
                        .map(|surface| surface.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                rows.push(
                    div()
                        .pl(px(MARK + GAP))
                        .child(muted_note(t, &note))
                        .into_any_element(),
                );
            }
        }
        rows
    }

    /// The popups the Effect applies to: one switch per kind.
    fn opt_effect_popups(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let kinds = assignment.popup_kinds();
        let mut rows: Vec<AnyElement> = Vec::new();
        for kind in PresentationKind::ALL {
            let chosen = kinds.contains(&kind);
            let (entity, id) = (cx.entity(), effect.id.clone());
            let help = match kind {
                PresentationKind::Flyout => {
                    "Sized to their content and anchored to their trigger: menus and Module flyouts."
                }
                PresentationKind::Panel => {
                    "A steady frame anchored to its trigger: notifications and the calendar."
                }
                PresentationKind::Overlay => {
                    "Cover the monitor or the work area, like the Launcher."
                }
            };
            let name = presentation_plural(kind);
            let toggle = Switch::new(
                element_id(&["presentation", &effect.id, kind.name()]),
                chosen,
            )
            .compact()
            .on_toggle(move |on, _, cx| {
                let id = id.clone();
                entity.update(cx, |shell, cx| {
                    shell.edit_effects(cx, |draft| {
                        draft.set_scope_presentation(&id, kind, on);
                    });
                });
            })
            .into_any_element();
            let mut row = Row::new(
                format!("opt-effect-scope-{}-{}", effect.id, kind.name()),
                name,
                toggle,
            )
            .inline(true);
            row.arrived = self.page_arrival_of(&[popup_arrival_key(&effect.id, kind)], false);
            row.name = Some(self.plain_row_target(
                t,
                SharedString::from(format!("rw-effect-scope-{}-{}", effect.id, kind.name())),
                name,
                format!("{} › Applies to", effect.name),
                help,
                cx,
            ));
            rows.push(row.render(t));
        }
        if kinds.is_empty() {
            // Liquid does not move popups, it only changes their material.
            let note = if effect.pairs_presentations() {
                "No Flyout, Panel or Overlay is chosen: popups keep their ordinary material."
            } else {
                "No Flyout, Panel or Overlay is chosen: popups appear and leave at once."
            };
            rows.push(muted_note(t, note));
        }
        rows
    }

    /// The settings: by situation when the Effect lays its page out, one by one otherwise. `scope`: the
    /// rows of what the Effect applies to, for the group that says it ([`Block::scope`]).
    /// `docks.shown`: the group of the Docks is shown (the page opened from a Bar or the Popups
    /// leaves it out).
    #[allow(clippy::too_many_arguments)]
    fn opt_effect_parameters(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        surface: Option<&str>,
        docks: EffectDocks,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let EffectDocks {
            switch: docks_switch,
            rows: scope,
            shown: with_docks,
        } = docks;
        // Popup motion lays its page out on a preview, its components and their timeline.
        if effect.id == crate::effects::popup_motion::EFFECT {
            let mut out: Vec<AnyElement> = Vec::new();
            if with_docks {
                out.extend(section(t, "opt-effect-scope", None, scope));
            }
            out.extend(self.opt_popup_motion(t, effect, assignment, surface, cx));
            return out;
        }
        let Some((blocks, known)) = grouped_blocks(effect, assignment) else {
            let rows = effect
                .params
                .iter()
                .map(|spec| self.opt_effect_row(t, effect, assignment, spec, surface, cx))
                .collect();
            return section(t, "opt-effect-params", None, rows)
                .into_iter()
                .collect();
        };
        let mut out: Vec<AnyElement> = Vec::new();
        let mut scope = Some(scope);
        let mut docks_switch = docks_switch;
        for (index, block) in blocks.into_iter().enumerate() {
            // The group of the Docks (the one `scope` leads) is theirs alone.
            if block.scope && !with_docks {
                continue;
            }
            // A part of Weather wears its switch and what it plays in its title.
            if block.switched && effect.id == crate::effects::weather::EFFECT {
                out.extend(self.opt_weather_part(t, effect, assignment, &block, surface, cx));
                continue;
            }
            let id = format!("opt-effect-block-{index}");
            // What the Effect applies to leads the group it belongs to.
            let lead = scope.take_if(|_| block.scope).unwrap_or_default();
            let rows = if block.dependents {
                self.opt_effect_situation(t, effect, assignment, &block, surface, cx)
            } else if block.switched {
                self.opt_effect_switched(t, effect, assignment, &block, surface, cx)
            } else {
                let mut rows = Vec::new();
                for spec in block.params.iter().filter_map(|name| effect.param(name)) {
                    rows.push(self.opt_effect_row(t, effect, assignment, spec, surface, cx));
                }
                rows
            };
            let rows: Vec<AnyElement> = lead.into_iter().chain(rows).collect();
            // The group of the Docks wears their switch in its title.
            let switch = docks_switch.take_if(|_| block.scope);
            let title = block.title.or_else(|| switch.as_ref().map(|_| "Docks"));
            match title {
                Some(title) => out.extend(self.opt_effect_part(
                    t,
                    &format!("{}:{index}", effect.id),
                    title,
                    switch,
                    rows,
                    cx,
                )),
                None => out.extend(section(t, id, None, rows)),
            }
        }
        // A parameter this layout does not know, from a later version of the manifest.
        let others: Vec<AnyElement> = effect
            .params
            .iter()
            .filter(|spec| !known.contains(&spec.name.as_str()))
            .map(|spec| self.opt_effect_row(t, effect, assignment, spec, surface, cx))
            .collect();
        out.extend(section(t, "opt-effect-others", None, others));
        out
    }

    /// A switch and the settings that only apply while it is on: they appear under it, indented,
    /// and are gone when it is off.
    fn opt_effect_switched(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        block: &Block,
        surface: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(lead) = block.params.first().and_then(|name| effect.param(name)) else {
            return Vec::new();
        };
        let mut rows = vec![self.opt_effect_row(t, effect, assignment, lead, surface, cx)];
        if assignment.value_of(surface, lead).as_bool() == Some(true) {
            let dependents: Vec<AnyElement> = block
                .params
                .iter()
                .skip(1)
                .filter_map(|name| effect.param(name))
                .map(|spec| self.opt_effect_row(t, effect, assignment, spec, surface, cx))
                .collect();
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .pl(px(CHILD_INDENT))
                    .children(dependents)
                    .into_any_element(),
            );
        }
        rows
    }

    /// A part of Weather: Wind, Rain or Lightning, its switch and its preview in its title,
    /// its settings under it while it is on.
    fn opt_weather_part(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        block: &Block,
        surface: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lead = block.params.first().and_then(|name| effect.param(name))?;
        let title = block.title?;
        let on = assignment.value_of(surface, lead).as_bool() == Some(true);
        let (entity, effect_id, name) = (cx.entity(), effect.id.clone(), lead.name.clone());
        let owner = surface.map(str::to_owned);
        let control = Switch::new(element_id(&["weather-part", &effect.id, &lead.name]), on)
            .compact()
            .on_toggle(move |on, _, cx| {
                let (effect_id, name, owner) = (effect_id.clone(), name.clone(), owner.clone());
                entity.update(cx, |shell, cx| {
                    shell.edit_effects(cx, |edit| {
                        edit.set_parameter(
                            &effect_id,
                            owner.as_deref(),
                            &name,
                            serde_json::Value::Bool(on),
                        );
                    });
                });
            })
            .into_any_element();
        let rows: Vec<AnyElement> = block
            .params
            .iter()
            .skip(1)
            .filter_map(|name| effect.param(name))
            .map(|spec| self.opt_effect_row(t, effect, assignment, spec, surface, cx))
            .collect();
        let preview_id = gpui::ElementId::Name(
            format!(
                "weather-{}-preview-{}",
                lead.name,
                surface.unwrap_or("common")
            )
            .into(),
        );
        let reduced = crate::motion::reduced_motion();
        let preview = match lead.name.as_str() {
            "wind" => crate::effects::windy::Preview::of(effect, assignment, surface)
                .cards(preview_id, reduced)
                .into_any_element(),
            part => crate::effects::weather::Preview::of(
                effect,
                assignment,
                surface,
                part == "lightning",
            )
            .cards(preview_id, reduced)
            .into_any_element(),
        };
        let aside = div()
            .w(px(loof_gpui_kit::preview_cards::CARD_WIDTH))
            .child(preview)
            .into_any_element();
        self.opt_effect_part_with(
            t,
            &format!("{}:{}", effect.id, lead.name),
            title,
            Some(aside),
            Some(PartSwitch {
                mark: None,
                control,
                on,
            }),
            rows,
            cx,
        )
    }

    /// A choice with cards and what hangs under it: one line, unfolded one at a time, since six
    /// grids of cards would not fit the column.
    fn opt_effect_situation(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        block: &Block,
        surface: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(spec) = block.params.first().and_then(|name| effect.param(name)) else {
            return Vec::new();
        };
        let c = t.colors;
        let open = self.carve.options.effect_open.as_deref() == Some(spec.name.as_str());
        let value = assignment.value_of(surface, spec);
        let word = value.as_str().unwrap_or_default();
        let shown = spec
            .choices
            .iter()
            .find(|choice| choice.value == word)
            .map_or_else(|| word.to_owned(), |choice| choice.label.clone());
        // The line above the cards says the choice (`Entrance · Zoom`): the chosen card does not.
        let line = param_line(
            effect,
            assignment,
            spec,
            surface,
            &self.settings,
            &cx.entity(),
            t,
        );
        let parts = effect_parts(&self.settings, effect, assignment, spec, surface, &line);
        let name = spec.name.clone();
        let state = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .text_size(px(t.typography.small))
                    .text_color(if line.explicit {
                        c.text_strong
                    } else {
                        c.text_muted
                    })
                    .child(SharedString::from(shown)),
            )
            .into_any_element();
        let mut row = Row::new(
            format!("opt-effect-situation-line-{}", spec.name),
            spec.label.clone(),
            state,
        )
        .inline(true);
        // A setting of an Effect the Theme carries is a row of the Theme: its mark, its
        // window and their actions come from the generic ladder, by its registry key.
        match self.opt_effect_theme_target(t, &effect.id, &spec.name, None, cx) {
            Some(name) => row.name = Some(name),
            None => {
                row.name = Some(self.effect_row_target(
                    t,
                    parts,
                    &effect.id,
                    Some(&spec.name),
                    surface,
                    cx,
                ));
                row.hint =
                    (surface.is_some() && line.explicit).then(|| "Overrides this Effect".into());
            }
        }
        row.error = line.issue.map(SharedString::from);
        // The chevron starts the line and the whole line unfolds; the value stays at the right.
        let entity = cx.entity();
        let head = activatable_row(
            div()
                .id(SharedString::from(format!(
                    "opt-effect-situation-{}",
                    spec.name
                )))
                .flex()
                .items_center()
                .gap(px(2.))
                .border_1()
                .border_color(gpui::transparent_black())
                .hover(move |style| style.bg(c.control_bg_hover))
                .child(
                    icon(
                        if open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        },
                        px(14.),
                    )
                    .flex_none()
                    .text_color(c.text_muted),
                )
                .child(div().flex_1().min_w_0().child(row.render(t))),
            t,
            move |_, cx| {
                let name = name.clone();
                entity.update(cx, |shell, cx| {
                    let next = (shell.carve.options.effect_open.as_deref() != Some(name.as_str()))
                        .then_some(name);
                    shell.carve.options.effect_open = next;
                    cx.notify();
                });
            },
        );
        let mut rows = vec![head.into_any_element()];
        if open {
            let panel = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .py(px(8.))
                .border_b_1()
                .border_color(c.border_subtle)
                // The cards and the notes start on the edge of the labels, as the rows above them.
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .pl(px(SITUATION_INDENT))
                        .when(crate::motion::reduced_motion(), |panel| {
                            panel.child(muted_note(t, REDUCED_MOTION))
                        })
                        .child(line.control),
                );
            let dependents: Vec<AnyElement> = block
                .params
                .iter()
                .skip(1)
                .filter_map(|name| effect.param(name))
                .map(|spec| self.opt_effect_row(t, effect, assignment, spec, surface, cx))
                .collect();
            rows.push(
                panel
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .pl(px(CHILD_INDENT))
                            .children(dependents),
                    )
                    .into_any_element(),
            );
        }
        rows
    }

    /// The level the settings of an Effect of the Theme are written at, as a page of Carve: the
    /// instance (`Only main-dock`), all the objects of the kind it was opened from, or, from
    /// `Effects`, all the objects of the first kind it reaches.
    pub(crate) fn opt_effect_level_selection(&self, effect: &EffectInfo) -> Selection {
        let place = &self.carve.place;
        match &place.effect_from {
            Some((kind, name)) if place.effect_only => {
                let mut selection = Selection::new(Object::instance(*kind, name.clone()));
                selection.set_scope(loof_settings_model::options::Scope::Here);
                selection
            }
            Some((kind, _)) => Selection::new(Object::Type { kind: *kind }),
            None if effect.targets_kind(Target::Dock) => Selection::new(Object::Type {
                kind: ObjectKind::Dock,
            }),
            None if effect.targets_kind(Target::Bar) => Selection::new(Object::Type {
                kind: ObjectKind::StatusBar,
            }),
            None => Selection::new(Object::Popups),
        }
    }

    /// The name of the row of the setting `name` of the Effect `id` when the Theme carries it: the
    /// target of a Theme row at the level of the page, by the registry key of the setting, read
    /// `label` when one is given. `None` for an Effect the Theme does not carry, or a setting the
    /// registry does not declare.
    fn opt_effect_theme_target(
        &mut self,
        t: &Tokens,
        id: &str,
        name: &str,
        label: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let node = self.settings.theme_effect_node(id)?;
        let key = loof_settings_model::theme_effects::theme_key(&node, name);
        let catalog = self.settings.effects_catalog();
        let selection = self.opt_effect_level_selection(catalog.effect(id)?);
        let input = self.settings.look_input_at(&selection);
        let row = loof_settings_model::theme_editor::look::build_row(&input, &key);
        drop(input);
        let mut row = row?;
        if let Some(label) = label {
            row.label = label.to_owned();
        }
        Some(self.look_row_target_at(t, selection, &row, &[key], cx))
    }

    /// The row of a setting.
    fn opt_effect_row(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        spec: &ParamSpec,
        surface: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.opt_effect_row_with(t, effect, assignment, spec, surface, None, None, cx)
    }

    /// The row of a setting, under `label` rather than its own and with `control` rather than the
    /// one of its kind when they are given (the page of Popup motion: `Duration`, a switch that
    /// copies the entrance).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn opt_effect_row_with(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        spec: &ParamSpec,
        surface: Option<&str>,
        label: Option<&str>,
        control: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut line = param_line(
            effect,
            assignment,
            spec,
            surface,
            &self.settings,
            &cx.entity(),
            t,
        );
        let parts = effect_parts(&self.settings, effect, assignment, spec, surface, &line);
        if let Some(control) = control {
            line.control = control;
        }
        let row = Row::new(
            format!(
                "opt-effect-row-{}-{}-{}",
                effect.id,
                spec.name,
                surface.unwrap_or("common")
            ),
            label.map_or_else(|| spec.label.clone(), str::to_owned),
            line.control,
        );
        let mut row = if line.wide {
            row
        } else if line.keeps_width {
            row.inline(true)
        } else {
            row.in_column().growing(line.slider)
        };
        // A setting of an Effect the Theme carries is a row of the Theme: its mark, its
        // window and their actions come from the generic ladder, by its registry key.
        match self.opt_effect_theme_target(t, &effect.id, &spec.name, label, cx) {
            Some(name) => row.name = Some(name),
            None => {
                row.name = Some(self.effect_row_target(
                    t,
                    parts,
                    &effect.id,
                    Some(&spec.name),
                    surface,
                    cx,
                ));
                row.hint =
                    (surface.is_some() && line.explicit).then(|| "Overrides this Effect".into());
            }
        }
        row.error = line.issue.map(SharedString::from);
        row.render(t)
    }
}

/// What the window of a setting's row says: its value and what it would be worth without a
/// value of its own, in words, and the change not saved yet.
fn effect_parts(
    model: &loof_settings_model::SettingsModel,
    effect: &EffectInfo,
    assignment: &Assignment,
    spec: &ParamSpec,
    surface: Option<&str>,
    line: &crate::effects::controls::ParamLine,
) -> EffectRowParts {
    let words = |value: &serde_json::Value| -> String {
        let text = value.as_str().unwrap_or_default();
        spec.choices
            .iter()
            .find(|choice| !text.is_empty() && choice.value == text)
            .map_or_else(
                || loof_settings_model::change_lines::describe_value(Some(value)),
                |choice| choice.label.clone(),
            )
    };
    let value = words(&assignment.value_of(surface, spec));
    let parent_value = match surface {
        Some(_) => words(&assignment.value_of(None, spec)),
        None => words(&spec.default),
    };
    let saved = model.effect_saved_parameter(&effect.id, surface, &spec.name);
    let unsaved = line
        .unsaved
        .then(|| {
            (
                saved.as_ref().map_or_else(|| parent_value.clone(), &words),
                value.clone(),
            )
        })
        .filter(|(was, now)| was != now);
    EffectRowParts {
        name: spec.label.clone(),
        crumb: format!("{} › Effects", effect.name),
        description: spec.description.clone(),
        surface: surface.map(str::to_owned),
        effect: effect.name.clone(),
        value,
        parent_value,
        explicit: line.explicit,
        unsaved,
        born_own: line.explicit && saved.is_none(),
    }
}

/// `all Docks`, `all Docks and Bars`, `all Docks, Bars and Popups`: everything an Effect of the
/// Theme reaches (Liquid reaches the popups too).
fn all_words(effect: &EffectInfo) -> String {
    let reached: Vec<&str> = [
        (Target::Dock, "Docks"),
        (Target::Bar, "Bars"),
        (Target::Surfaces, "Popups"),
    ]
    .into_iter()
    .filter(|(target, _)| effect.targets_kind(*target))
    .map(|(_, word)| word)
    .collect();
    match reached.as_slice() {
        [] => "all Popups".to_owned(),
        [one] => format!("all {one}"),
        [rest @ .., last] => format!("all {} and {last}", rest.join(", ")),
    }
}

/// The side of the scene of an Effect on the page `Effects`, as a row of the Library shows it.
const EFFECTS_PREVIEW: f32 = 56.;

/// Where an Effect plays, as the tags of the Library say it: `Dock`, `Bar`, `Popup`.
fn effect_tags(effect: &EffectInfo) -> Vec<String> {
    [
        (Target::Dock, "Dock"),
        (Target::Bar, "Bar"),
        (Target::Surfaces, "Popup"),
    ]
    .into_iter()
    .filter(|(target, _)| effect.targets.contains(target))
    .map(|(_, tag)| tag.to_owned())
    .collect()
}

/// The choice of `Applies to` that gives an Effect of the Docks and of the popups to no Dock.
const NO_SURFACE: &str = "none";

/// `Bar`, `Dock`.
fn kind_singular(kind: Target) -> &'static str {
    if kind == Target::Bar { "Bar" } else { "Dock" }
}

/// Who receives the Effect where its scope puts it, under the `Applies to` row: `main-dock, side-dock`,
/// or why nobody does.
fn receiving_note(
    catalog: &loof_settings_model::effects::Catalog,
    effect: &EffectInfo,
    assignment: &Assignment,
    instances_only: bool,
) -> String {
    // The popups of an Effect that has them beside its Docks are said by their own switches.
    let mut receiving = catalog.effect_surfaces(effect, assignment);
    receiving.retain(|surface| !(instances_only && surface.virtual_surface));
    if receiving.is_empty() {
        return "No instance receives this Effect where it applies.".to_owned();
    }
    let names: Vec<String> = receiving
        .iter()
        .map(|surface| {
            if surface.virtual_surface && surface.kind == Target::NotificationPanel {
                "the notification panel".to_owned()
            } else {
                surface.id.clone()
            }
        })
        .collect();
    names.join(", ")
}

/// The scenario of the animated cards frozen at a moment of their demonstration, for the design
/// review of the animations: `LOOF_SETTINGS_GPUI_SHELL_DEMO=carve-effect-play:launch=ripple@700,
/// focus=press@325!` is the page of Dock app response with the cards of `Launch` and `Focus` stopped at 700 and 325 ms
/// (the situation named first is the one unfolded; `!` after the time shows the card hovered, `rest@0`
/// leaves the whole grid at rest). Never active without the variable.
pub(crate) struct Play {
    /// The Carve scenario that opens the page of the Effect.
    pub page: &'static str,
    /// The situation to unfold: the setting of the first card frozen.
    pub situation: String,
}

/// Reads a `carve-effect-play:…` scenario, freezing its cards (see [`Play`]); `None` for any other
/// name.
pub(crate) fn demo_play(name: &str) -> Option<Play> {
    let (page, cards) = if let Some(cards) = name.strip_prefix("carve-effect-play:") {
        ("carve-effect", cards)
    } else if let Some(cards) = name.strip_prefix("carve-effect-liquid-play:") {
        ("carve-effect-liquid", cards)
    } else if let Some(cards) = name.strip_prefix("carve-effect-weather-play:") {
        ("carve-effect-weather", cards)
    } else {
        return None;
    };
    let situation = cards.split(',').next()?.split_once('=')?.0.to_owned();
    crate::effects::demo::freeze(cards);
    Some(Play { page, situation })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::effects::demo::{frozen, snapshot};

    #[test]
    fn the_page_of_an_effect_opened_from_an_object_lists_only_its_part() {
        let dock = (ObjectKind::Dock, "main".to_owned());
        let bar = (ObjectKind::StatusBar, "top".to_owned());
        assert_eq!(part_of(&Object::Popups, None), Some(EffectPart::Popups));
        assert_eq!(
            part_of(&Object::instance(ObjectKind::Dock, "main"), Some(&dock)),
            Some(EffectPart::Docks)
        );
        assert_eq!(
            part_of(&Object::instance(ObjectKind::StatusBar, "top"), Some(&bar)),
            Some(EffectPart::Bars)
        );
        assert_eq!(part_of(&Object::effect("gloof-liquid"), None), None);
    }

    #[test]
    fn edit_arrives_on_the_switch_of_the_kind_of_popup_it_was_pressed_on() {
        let flyouts = Selection::new(Object::Popups).with_reach(
            loof_settings_model::carve::Reach::narrow(PresentationKind::Flyout.name()),
        );
        assert_eq!(
            effect_page_arrival_key("gloof-liquid", &flyouts),
            popup_arrival_key("gloof-liquid", PresentationKind::Flyout)
        );
        let dock = Selection::new(Object::instance(ObjectKind::Dock, "main"));
        assert_eq!(
            effect_page_arrival_key("gloof-liquid", &dock),
            enabled_arrival_key("gloof-liquid")
        );
    }

    fn spec_of(effect: &str, name: &str) -> ParamSpec {
        let mut model = loof_settings_model::SettingsModel::new();
        let demo = crate::offline::demo_snapshot();
        model
            .adopt_snapshot(&loof_settings_model::Snapshot {
                revision: demo.revision,
                config: demo.config,
                registry: demo.registry,
                appearance: demo.appearance,
                effects: snapshot(),
            })
            .expect("the demo snapshot is valid");
        model
            .effects_catalog()
            .effects
            .iter()
            .find(|info| info.id == effect)
            .and_then(|info| info.param(name))
            .cloned()
            .unwrap_or_else(|| panic!("{effect} {name}"))
    }

    #[test]
    fn the_play_scenarios_freeze_their_cards_and_unfold_the_first_situation() {
        const APP_RESPONSE: &str = "gloof-dock-app-response";
        let play = demo_play("carve-effect-play:launch=ripple@700,focus=press@325!")
            .expect("a play scenario");
        assert_eq!(play.page, "carve-effect");
        assert_eq!(play.situation, "launch");
        let launch = spec_of(APP_RESPONSE, "launch");
        let (card, elapsed, hover) = frozen(APP_RESPONSE, "launch", &launch).expect("frozen");
        assert_eq!(launch.choices[card].value, "ripple");
        assert_eq!((elapsed, hover), (Duration::from_millis(700), false));
        // `!` shows the card hovered.
        let focus = spec_of(APP_RESPONSE, "focus");
        let (card, elapsed, hover) = frozen(APP_RESPONSE, "focus", &focus).expect("frozen");
        assert_eq!(focus.choices[card].value, "press");
        assert_eq!((elapsed, hover), (Duration::from_millis(325), true));
        // The cards of another Effect, and of a situation not named, are not frozen.
        assert!(frozen("gloof-dock-organic-motion", "launch", &launch).is_none());
        assert!(
            frozen(
                APP_RESPONSE,
                "attention",
                &spec_of(APP_RESPONSE, "attention")
            )
            .is_none()
        );

        // The other names are not one, Popup motion's cards of version 2 included.
        for name in [
            "carve-effect",
            "carve-effect-motion",
            "carve-effect-motion-play:exit=reverse@500!",
            "carve-popups",
            "carve-effect-play",
        ] {
            assert!(demo_play(name).is_none(), "{name}");
        }
        // Nothing frozen after the colon: no situation to unfold.
        assert!(demo_play("carve-effect-play:").is_none());
    }
}
