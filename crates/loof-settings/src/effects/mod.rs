//! What the page of an Effect shares: the page itself is Carve's
//! (`carve/options/effect.rs`), these are the parts it draws with.
//!
//! All the state is in the model ([`loof_settings_model::effects`]): enabling an Effect, changing
//! its scope, writing a setting or an override modifies the **live draft** of the Effects. Each
//! change goes through [`Shell::edit_effects`], which schedules the preview
//! (`settings.effects.preview`, coalesced by the shell); Save keeps, Discard returns to the saved
//! state, and the preview ends at Save, at Discard and at close (see `app.rs`). The settings are
//! rendered by the `kind` → widget table of [`crate::kinds`], with no code specific to an Effect.
//!
//! | Module        | Content                                                              |
//! | ------------- | -------------------------------------------------------------------- |
//! | [`controls`]  | a setting: label, constraints, error, widget by `kind`               |
//! | `app_response`| Dock app response: the page grouped by situation, the animated previews  |
//! | `mini_dock`   | the Dock icon on which a card plays its animation (Dock app response)     |
//! | `liquid`      | Liquid: the cards of its character, a row of icons floating on the water of the Dock |
//! | `organic_motion` | Dock organic motion: the page grouped by Magnification and Drag |
//! | `popup_motion` | Popup motion: its presets, the preview of its score, its components, their curves and their timeline |
//! | `windy`       | The Wind of Weather: the card that plays a gust over a row of Dock icons |
//! | `weather`     | Weather: its Wind, Rain and Lightning, and the cards that play drops or a strike on a Dock |
//! | `popup_card`  | the small Presentation the cards of Liquid's popups open and close |
//! | [`demo`]      | snapshot and frozen cards of the demonstration without a core (captures) |
//!
//! Labels: "surface" no longer designates a Bar or a Dock; an override is called
//! "Dock override" or "Status bar override".

use gpui::{AnyElement, Context, ElementId, IntoElement, SharedString, div, prelude::*, px};
use loof_gpui_kit::banner::{Banner, BannerKind};
use loof_settings_model::effects::{EffectInfo, EffectsIssues};
use loof_settings_model::theme_effects::EffectEdit;

use crate::app::Shell;

mod app_response;
pub(crate) use app_response::Block;
pub mod controls;
pub mod demo;
mod liquid;
mod liquid_popup;
mod mini_dock;
mod organic_motion;
mod popup_card;
pub(crate) mod popup_motion;
pub(crate) mod weather;
pub(crate) mod windy;

/// How an Effect that lays its page out groups its parameters, and the parameters that layout knows.
/// `None` for the others, whose parameters come one by one.
pub(crate) fn grouped_blocks(
    effect: &EffectInfo,
    assignment: &loof_settings_model::effects::Assignment,
) -> Option<(Vec<Block>, &'static [&'static str])> {
    if effect.id == app_response::EFFECT {
        let chosen = |name: &str| {
            effect
                .param(name)
                .and_then(|spec| assignment.value_of(None, spec).as_str().map(str::to_owned))
                .unwrap_or_default()
        };
        let choices = app_response::OwnedChoices::read(chosen);
        Some((
            app_response::blocks(choices.as_choices()),
            &app_response::KNOWN,
        ))
    } else if effect.id == organic_motion::EFFECT {
        Some((
            organic_motion::blocks_of(effect, assignment),
            &organic_motion::KNOWN,
        ))
    } else if effect.id == liquid::EFFECT {
        Some((liquid::blocks(), &liquid::KNOWN))
    } else if effect.id == weather::EFFECT {
        Some((weather::blocks(), &weather::KNOWN))
    } else {
        None
    }
}

impl Shell {
    /// Modifies the Effects draft: the live preview follows (coalesced), the paint updates.
    ///
    /// The settings of a bundled Effect are the Theme's: its gestures write the Theme and
    /// the layers of the instances ([`EffectEdit`]), so the Theme the page writes is opened first,
    /// as for a row of the Look face.
    pub fn edit_effects(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut EffectEdit<'_>)) {
        if !self.settings.effects().is_available() {
            return;
        }
        if !self.look_open_document() {
            self.toast(
                loof_gpui_kit::toast::ToastKind::Error,
                "Another Theme has unsaved changes: save or discard them first.",
                cx,
            );
            return;
        }
        edit(&mut self.settings.edit_effect());
        self.changed(cx);
    }

    /// Like [`Shell::edit_effects`], for a gesture that needs the whole model (the registry and
    /// the values of the active Theme: choosing a Theme token for a setting).
    pub fn edit_effects_model(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut loof_settings_model::SettingsModel),
    ) {
        if !self.settings.effects().is_available() {
            return;
        }
        edit(&mut self.settings);
        self.changed(cx);
    }
}

/// The banner of the problems that block Save: one row per refused setting or contested area
/// (`effectParameterIssueMarkup`, `effect-conflicts`). For a given Effect: only its own.
pub(crate) fn issues_banner(issues: &EffectsIssues, only: Option<&str>) -> Option<AnyElement> {
    let parameters: Vec<String> = issues
        .parameters
        .iter()
        .filter(|issue| only.is_none_or(|id| issue.effect == id))
        .map(|issue| issue.message_with_location())
        .collect();
    let conflicts: Vec<String> = issues
        .conflicts
        .iter()
        .filter(|conflict| {
            only.is_none_or(|id| conflict.first_effect == id || conflict.second_effect == id)
        })
        .map(|conflict| conflict.message())
        .collect();
    let total = parameters.len() + conflicts.len();
    if total == 0 {
        return None;
    }
    const SHOWN: usize = 6;
    let mut lines: Vec<String> = parameters.into_iter().chain(conflicts).collect();
    let hidden = lines.len().saturating_sub(SHOWN);
    lines.truncate(SHOWN);
    if hidden > 0 {
        lines.push(format!("…and {hidden} more."));
    }
    let title = format!(
        "{total} problem{} block{} Save",
        if total == 1 { "" } else { "s" },
        if total == 1 { "s" } else { "" }
    );
    Some(
        Banner::new("effects-issues", BannerKind::Danger, lines.join("\n"))
            .title(title)
            .into_any_element(),
    )
}

/// The banner of the problems of the saved assignments: nothing in it blocks Save, it says
/// what does not apply (refused value, unusable scope, contested area, missing package). For
/// a given Effect: only its own, and the button that gives the refused values their default back.
pub(crate) fn stored_issues_banner(
    shell: &Shell,
    only: Option<&str>,
    entity: &gpui::Entity<Shell>,
) -> Option<AnyElement> {
    let catalog = shell.settings.effects_catalog();
    let issues: Vec<_> = shell
        .settings
        .effects()
        .stored_issues()
        .into_iter()
        .filter(|issue| only.is_none_or(|id| issue.effect == id))
        .collect();
    if issues.is_empty() {
        return None;
    }
    const SHOWN: usize = 6;
    let mut lines: Vec<String> = issues
        .iter()
        .take(SHOWN)
        .map(|issue| match (only, catalog.effect(&issue.effect)) {
            (Some(_), _) => issue.message.clone(),
            (None, Some(effect)) => format!("{}: {}", effect.name, issue.message),
            (None, None) => format!("{}: {}", issue.effect, issue.message),
        })
        .collect();
    if issues.len() > SHOWN {
        lines.push(format!("…and {} more.", issues.len() - SHOWN));
    }
    let title = format!(
        "{} saved setting{} ignored",
        issues.len(),
        if issues.len() == 1 { " is" } else { "s are" }
    );
    let text = format!(
        "{}\nRefused values use their default; the rest keeps applying.",
        lines.join("\n")
    );
    let banner = Banner::new(
        element_id(&["stored-issues", only.unwrap_or("all")]),
        BannerKind::Warning,
        text,
    )
    .title(title);
    let refused = issues.iter().any(|issue| issue.parameter.is_some());
    let Some(effect) = only.filter(|_| refused) else {
        return Some(banner.into_any_element());
    };
    let reset = {
        let (entity, effect) = (entity.clone(), effect.to_owned());
        loof_gpui_kit::button::Button::new(
            element_id(&["stored-issues-reset", &effect]),
            "Reset ignored values",
        )
        .small()
        .tooltip("Remove the refused values from your unsaved changes: their defaults take over")
        .on_click(move |_, cx| {
            let effect = effect.clone();
            entity.update(cx, |shell, cx| {
                shell.edit_effects(cx, |draft| {
                    draft.clear_refused_values(&effect);
                });
            });
        })
    };
    Some(
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .child(banner)
            .child(reset)
            .into_any_element(),
    )
}

/// A composed element identifier: `fx-<part>-<part>`.
pub(crate) fn element_id(parts: &[&str]) -> ElementId {
    ElementId::from(SharedString::from(format!("fx-{}", parts.join("-"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_issues_banner_lists_only_the_requested_effect() {
        use loof_settings_model::effects::{ParameterIssue, ZoneConflict};
        let issues = EffectsIssues {
            conflicts: vec![ZoneConflict {
                surface: "dock".into(),
                zone: "dock.icon.transform".into(),
                first_effect: "a".into(),
                second_effect: "b".into(),
            }],
            parameters: vec![ParameterIssue {
                effect: "a".into(),
                effect_name: "A".into(),
                name: "x".into(),
                surface: None,
                message: "x must be between 1 and 2.".into(),
            }],
        };
        assert!(issues_banner(&issues, None).is_some());
        assert!(issues_banner(&issues, Some("a")).is_some());
        assert!(
            issues_banner(&issues, Some("b")).is_some(),
            "b is in the conflict"
        );
        assert!(issues_banner(&issues, Some("c")).is_none());
        assert!(issues_banner(&EffectsIssues::default(), None).is_none());
    }
}
