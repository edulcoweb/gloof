//! The Try on band: a Setup is on the desktop as drafts, and the user decides.
//! It sits under the header of the page where the Try on was made (Library › Setups) and under the
//! header of Carve; the Try on never changes the page.
//!
//! ```text
//! Trying on Night Harbor by Mira                          [Go back] [Keep]
//! Theme Nord · Layer Frosted dock · 2 Effects · 1 Bar, 2 Docks
//! Changes your Theme and 1 Layer now, and your layout when you keep it.  ↻
//!  · Theme midnight is not installed; Nord is used instead
//! It names the wallpaper “Harbor at dusk”. Yours is unchanged.
//! ```
//!
//! - The two lines under the headline are the model's: what the Setup **contains**, by name,
//!   and what it **changes on this desktop**, from the plan alone. Nothing is guessed: a line the plan
//!   cannot back is not printed.
//! - **Keep** is the single Save: it opens the recap, where every change the Setup wrote is a
//!   sentence with its scope that can be unchecked. Nothing is saved before that.
//! - **Go back** takes off exactly what the Try on wrote ([`Shell::library_go_back`]); a change the
//!   user made since stays.
//! - A Setup is taken whole ([`loof_settings_model::SettingsModel::try_on_whole`]): its layout is a
//!   draft too, which shows at the Keep and restarts the shell (the ↻ mark). There is no
//!   `Use it too`: to take only a part, the user leaves it out of the Keep recap, or picks a Theme.
//!
//! What the Setup *would* do is decided by the model ([`loof_settings_model::setup`]); the band
//! only says it. It sits between the header and the face, and is absent when nothing is being
//! tried on.

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::cost::CostBadge;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::tokens::{Tokens, mix_hsla};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::cost::Cost;
use loof_settings_model::setup::{TryOn, dropped_sentence};

use crate::app::Shell;
use crate::chrome::kit_cost;

/// The most sentences about what was left out the band prints; the rest is counted.
const MOST_NOTES: usize = 3;

/// Why nothing edits while a Setup is tried on: a Setup sets everything up at once, it is
/// not a base for touch-ups. `Keep` or `Go back` comes first.
pub(crate) const LOCKED_BY_TRY_ON: &str =
    "While you try a desktop on, nothing else changes. Keep it or go back first.";

impl Shell {
    /// A Setup is being tried on: what edits is inert or hidden until `Keep` or `Go back`.
    pub(crate) fn locked_by_try_on(&self) -> bool {
        self.settings.trying_on().is_some()
    }

    /// Carve's body while a Setup is tried on: no Look, no Options, nothing to Pick, Place, Add or
    /// Remove; the sentence says why, under the band that holds the two ways out.
    pub(crate) fn carve_locked_body(&self, t: &Tokens) -> AnyElement {
        let c = &t.colors;
        // The sentence keeps the width and the margins of the page, as the band over it does.
        let line = div()
            .flex()
            .items_start()
            .gap(px(t.spacing.sm))
            .px(px(t.spacing.page_padding))
            .py(px(t.spacing.xl))
            .child(
                div()
                    .flex_none()
                    .pt(px(1.))
                    .child(icon(Icon::Lock, px(14.)).text_color(c.text_muted)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t.typography.body))
                    .text_color(c.text_muted)
                    .child(LOCKED_BY_TRY_ON),
            );
        div()
            .id("carve-locked")
            .flex_1()
            .min_h_0()
            .child(crate::layout::centered(line))
            .into_any_element()
    }

    /// The guard of a gesture that would write a draft: refused with the sentence while a Setup is
    /// tried on. True when it was refused.
    pub(crate) fn refuse_while_trying_on(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.locked_by_try_on() {
            return false;
        }
        self.toast(loof_gpui_kit::toast::ToastKind::Info, LOCKED_BY_TRY_ON, cx);
        true
    }
}

/// What the band says, without a view: a Try on in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Band {
    /// « Trying on Night Harbor by Mira ».
    pub headline: String,
    /// « Theme Nord · Layer Frosted dock · 2 Effects · 1 Bar, 2 Docks »: what the Setup contains.
    pub contents: Option<String>,
    /// The names behind a counted part (« Layers: A, B »), for a tooltip.
    pub contents_names: Option<String>,
    /// « Changes your Theme and 1 Layer. Your layout stays. »: what Try on changes on this desktop.
    pub changes: Option<String>,
    /// The layout of the Setup waits for the Keep, and restarts the shell then.
    pub layout_restarts: bool,
    /// The desktop already is what the Setup says.
    pub changes_nothing: bool,
    /// What was left out, and the wallpaper it names.
    pub notes: Vec<String>,
}

/// Puts a Try on in words.
pub fn band_of(try_on: &TryOn) -> Band {
    let plan = try_on.plan();
    let mut notes: Vec<String> = plan
        .left_out
        .iter()
        .map(|left| left.sentence())
        .chain(plan.not_included.iter().map(dropped_sentence))
        .collect();
    let counted = notes.len();
    if counted > MOST_NOTES {
        notes.truncate(MOST_NOTES);
        notes.push(format!("and {} more left out", counted - MOST_NOTES));
    }
    if let Some(wallpaper) = &plan.wallpaper {
        let named = wallpaper
            .title
            .as_deref()
            .map_or_else(|| "a wallpaper".to_owned(), |title| format!("“{title}”"));
        notes.push(format!(
            "It names the wallpaper {named}. Your Windows wallpaper is unchanged."
        ));
    }
    Band {
        headline: try_on.headline(),
        contents: Some(plan.contents.sentence()).filter(|sentence| !sentence.is_empty()),
        contents_names: plan.contents.names(),
        changes: plan.changes_line(try_on.used_layout()),
        layout_restarts: try_on.used_layout()
            && plan.layout.as_ref().is_some_and(|layout| layout.restarts),
        changes_nothing: plan.changes_nothing(),
        notes,
    }
}

impl Shell {
    /// The band under the header, while a Setup is being tried on. `wide`: the page is wide (the
    /// Library), so the two ways out sit beside the text; in Carve's column they sit under it.
    pub(crate) fn render_try_on_band(
        &mut self,
        t: &Tokens,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // A Try on whose writes were saved or discarded is over.
        self.settle_try_on();
        let band = band_of(self.settings.trying_on()?);
        let entity = cx.entity();
        let c = &t.colors;
        let busy = self.busy();

        let keep = {
            let entity = entity.clone();
            // The two ways out stand out of the band (owner's review of 5 Dec): full size, each with
            // its glyph.
            Button::new("try-on-keep", "Keep")
                .icon(Icon::Check)
                .primary()
                .disabled(busy)
                .tooltip(
                    "Review what this desktop changes, then Save. Nothing is saved before that.",
                )
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.library_keep_try_on(cx));
                })
        };
        let back = {
            let entity = entity.clone();
            Button::new("try-on-back", "Go back")
                .icon(Icon::Undo)
                .tooltip("Take the desktop off again. What you changed since stays.")
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.library_go_back(cx));
                })
        };
        // The name may be long and the window is narrow: the headline wraps, and the two ways out
        // sit under it, at the end.
        let headline = div()
            .flex()
            .items_start()
            .gap(px(t.spacing.md))
            .child(
                div()
                    .flex_none()
                    .pt(px(2.))
                    .child(icon(Icon::Palette, px(14.)).text_color(c.warn)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t.typography.label))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_strong)
                    .child(SharedString::from(band.headline)),
            );
        let ways_out = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(px(t.spacing.sm))
            .child(back)
            .child(keep);

        let quiet = |text: String| {
            div()
                .text_size(px(t.typography.small))
                .text_color(c.text_muted)
                .child(SharedString::from(text))
        };
        // What it holds, and what that changes here. The names behind a counted part are the tooltip.
        let contents = band.contents.clone().map(|sentence| {
            div()
                .id("try-on-contents")
                .min_w_0()
                .text_size(px(t.typography.small))
                .text_color(c.text)
                .when_some(band.contents_names.clone(), |line, names| {
                    line.tooltip(tooltip_text(names))
                })
                .child(SharedString::from(sentence))
        });
        // What it changes: the cost mark closes the line when the layout restarts the shell.
        let changes = band.changes.clone().map(|text| {
            div()
                .flex()
                .items_center()
                .gap(px(t.spacing.xs))
                .child(quiet(text))
                .when(band.layout_restarts, |line| {
                    line.child(CostBadge::new(kit_cost(Cost::Restart)).small())
                })
        });
        let text = div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            .min_w_0()
            .child(headline)
            .children(contents)
            .children(changes)
            .children(
                band.changes_nothing
                    .then(|| quiet("Your desktop already looks like this.".to_owned())),
            )
            .children(band.notes.into_iter().map(quiet));
        // A state to leave, not a page: the band wears the warning tint across the whole width, and
        // its words keep the width and the margins of the page under it (owner's review of 5 Dec).
        let inner = div()
            .flex()
            .px(px(t.spacing.page_padding))
            .py(px(t.spacing.md));
        let inner = if wide {
            inner
                .items_end()
                .gap(px(t.spacing.xl))
                .child(text.flex_1())
                .child(ways_out)
        } else {
            inner
                .flex_col()
                .gap(px(t.spacing.sm))
                .child(text)
                .child(ways_out)
        };
        Some(
            div()
                .id("try-on-band")
                .flex_none()
                .w_full()
                .border_t_1()
                .border_b_1()
                .border_color(mix_hsla(c.warn, 45., c.surface))
                .bg(mix_hsla(c.warn, 12., c.surface))
                .child(crate::layout::centered(inner))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use loof_ipc::setup::{Dropped, DroppedKind};
    use loof_settings_model::SettingsModel;
    use loof_settings_model::setup::{TryOnPlan, plan_try_on};
    use serde_json::json;

    use super::*;

    /// A model on the demonstration snapshot, as the captures have it.
    fn model() -> SettingsModel {
        let snapshot = crate::offline::demo_snapshot();
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&loof_settings_model::Snapshot {
                revision: snapshot.revision.clone(),
                config: snapshot.config.clone(),
                registry: snapshot.registry.clone(),
                appearance: snapshot.appearance.clone(),
                effects: snapshot.effects.clone(),
            })
            .expect("the demonstration snapshot is adopted");
        model
    }

    fn analysis(manifest: serde_json::Value) -> loof_ipc::setup::SetupAnalysis {
        serde_json::from_value(json!({
            "manifest": manifest,
            "compatibility": { "current_config_version": 12, "gloof_ok": true },
        }))
        .expect("an analysis")
    }

    #[test]
    fn the_band_says_who_made_the_setup_and_what_it_names() {
        let mut model = model();
        let analysis = analysis(json!({
            "format": 1, "id": "quiet", "name": "Quiet Desk", "author": "Mira", "version": "1.0.0",
            "theme": { "base": { "id": "no-such-theme" } },
            "wallpaper": { "title": "Harbor at dusk", "credit": "Photo by Sam" },
        }));
        let try_on = model.try_on_setup(&analysis).clone();
        let band = band_of(&try_on);
        assert_eq!(band.headline, "Trying on Quiet Desk by Mira");
        assert!(!band.layout_restarts);
        // The Theme it asks for is missing: the sentence says what stays, and the wallpaper is
        // named without being set.
        assert!(
            band.notes
                .iter()
                .any(|note| note.contains("no-such-theme") && note.contains("not installed")),
            "{:?}",
            band.notes
        );
        assert!(
            band.notes
                .last()
                .is_some_and(|note| note.contains("“Harbor at dusk”")
                    && note.contains("Your Windows wallpaper is unchanged")),
            "{:?}",
            band.notes
        );
    }

    #[test]
    fn the_band_says_what_the_setup_contains_and_what_it_changes_here() {
        let mut model = model();
        let twin = analysis(json!({
            "format": 1, "id": "twin", "name": "Twin Docks", "version": "1.0.0",
            "requires": { "config": 12 },
            "theme": { "base": { "id": "no-such-theme" } },
            "desktop": { "surfaces": [
                { "type": "dock", "name": "left-dock", "screen": "main", "edge": "left" },
                { "type": "dock", "name": "right-dock", "screen": "main", "edge": "right" },
            ] },
            "screens": [{ "id": "main", "role": "primary" }],
        }));
        let try_on = model.try_on_setup(&twin).clone();
        let band = band_of(&try_on);
        // The Theme it names is not installed, so it is not on the contents line (a note says so);
        // the layout is counted, and nothing live changes: the line of changes stays silent.
        assert_eq!(band.contents.as_deref(), Some("2 Docks"));
        assert_eq!(band.changes, None);
        assert_eq!(band.contents_names, None);
        // Taking the layout makes it a change.
        model.use_try_on_layout().expect("the layout is taken");
        let band = band_of(model.trying_on().expect("still trying on"));
        assert_eq!(
            band.changes.as_deref(),
            Some("Changes your layout when you keep it.")
        );

        // A look: the Theme and the layer, by name. The Theme is already the base here, so only the
        // layer is a change, and the layout stays.
        let mut model = self::model();
        let look = analysis(json!({
            "format": 1, "id": "look", "name": "Look", "version": "1.0.0",
            "theme": { "base": { "id": "gloof" }, "layers": [{ "id": "wide-dock" }] },
        }));
        let band = band_of(&model.try_on_setup(&look).clone());
        assert_eq!(
            band.contents.as_deref(),
            Some("Theme Gloof · Layer Wide dock")
        );
        assert_eq!(
            band.changes.as_deref(),
            Some("Changes 1 Layer. Your layout stays.")
        );
    }

    #[test]
    fn a_setup_is_taken_whole_and_its_layout_needs_no_restart() {
        let mut model = model();
        let analysis = analysis(json!({
            "format": 1, "id": "twin", "name": "Twin Docks", "version": "1.0.0",
            "requires": { "config": 12 },
            "desktop": { "surfaces": [
                { "type": "dock", "name": "left-dock", "screen": "main", "edge": "left" },
                { "type": "dock", "name": "right-dock", "screen": "main", "edge": "right" },
            ] },
            "screens": [{ "id": "main", "role": "primary" }],
        }));
        let plan: TryOnPlan = plan_try_on(&analysis, &model);
        assert!(
            plan.layout.is_some(),
            "the demonstration desktop has other Surfaces"
        );
        let try_on = model.try_on_whole(&analysis).clone();
        let band = band_of(&try_on);
        // New Docks come at Save by a relaunch of the host alone: no restart mark.
        assert!(!band.layout_restarts);
        assert_eq!(
            band.changes.as_deref(),
            Some("Changes your layout when you keep it.")
        );
        // Going back takes the layout off with the rest.
        model.go_back().expect("go back");
        assert!(!model.has_pending_changes());
    }

    #[test]
    fn what_was_left_out_is_counted_after_three_sentences() {
        let mut model = model();
        let mut analysis = analysis(json!({
            "format": 1, "id": "plain", "name": "Plain", "version": "1.0.0",
        }));
        analysis.dropped = (0..5)
            .map(|_| Dropped {
                kind: DroppedKind::PinnedItems,
                count: 1,
                names: Vec::new(),
            })
            .collect();
        let try_on = model.try_on_setup(&analysis).clone();
        let band = band_of(&try_on);
        assert_eq!(band.notes.len(), MOST_NOTES + 1);
        assert_eq!(
            band.notes.last().map(String::as_str),
            Some("and 2 more left out")
        );
    }
}
