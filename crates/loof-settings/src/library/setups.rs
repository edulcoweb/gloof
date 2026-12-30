//! What the Setups tab of the Library adds to the common rows.
//!
//! A Setup is a row like the others: its drawing in the square of the preview
//! ([`super::mini::setup_mini`]: the Theme's plane, each Status bar and Dock at its edge, a pip for
//! each Module), who made it, what it contains (`Theme Daylight · Layer Frosted dock · Effect
//! Magnification · 1 Bar, 1 Dock`) and `Try on`. Here live what is proper to it: the empty line
//! with its two ways to get one, the wide drawing of the sheet, `Share` and the import conflict.
//!
//! What a row draws is not in the snapshot, which lists identities: the view asks the core for the
//! Setups it shows ([`Shell::library_analyse_setups`]) and a row without its answer yet is a plain
//! frame.

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, ParentElement, Styled, Window, div,
    px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::dialog::Dialog;
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::tokens::Tokens;
use loof_ipc::setup::Conflict;
use loof_settings_model::catalog::{Sheet, Visual};
use loof_settings_model::route::LibraryTab;

use super::TryOnAnswer;
use super::mini::setup_mini;
use super::view::ROW_PAD_X;
use crate::app::Shell;

/// The proportion of the drawing: a 16:10 screen.
pub(super) const SCREEN_RATIO: f32 = 0.625;
/// The drawing in the sheet: the width of its content beside the list (348 px, 16 px margins).
pub(super) const SHEET_PICTURE: f32 = 316.;

/// « “Night Harbor” is already in your Setups… »: the core names the Setup between backticks.
pub fn conflict_message(core_text: &str) -> String {
    let name = core_text
        .split('`')
        .nth(1)
        .filter(|name| !name.is_empty() && core_text.matches('`').count() >= 2);
    match name {
        Some(name) => {
            format!("“{name}” is already in your shared desktops. Update it with this file, or keep both?")
        }
        None => "This desktop is already in your shared desktops. Update it with this file, or keep both?"
            .to_owned(),
    }
}

/// « Trying on Nord Compact starts from your saved desktop… »: why the Try on waits.
pub fn try_on_ask_message(setup: &str, count: usize) -> String {
    let changes = crate::chrome::changes_text(count);
    let them = if count == 1 { "it" } else { "them" };
    format!(
        "Trying on {setup} starts from your saved desktop. You have {changes} not saved yet: save {them} or discard {them} first."
    )
}

impl Shell {
    /// « Save your changes first? »: a Try on asked while the drafts hold changes of the user's own.
    pub(crate) fn render_try_on_ask_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.library.try_on_ask.as_ref()?;
        let name = self
            .settings
            .setups()
            .entry(id)
            .map_or_else(|| "this desktop".to_owned(), |entry| entry.name.clone());
        let count: usize = self
            .settings
            .pending_changes()
            .iter()
            .map(|change| change.count)
            .sum();
        let entity = cx.entity();
        let answer = |answer: Option<TryOnAnswer>| {
            let entity = entity.clone();
            move |_: &mut Window, cx: &mut App| {
                entity.update(cx, |shell, cx| shell.library_answer_try_on(answer, cx));
            }
        };
        let dialog = Dialog::new("try-on-ask")
            .width(440.)
            .title("Save your changes first?")
            .description(try_on_ask_message(&name, count))
            .on_dismiss(answer(None))
            .action(
                Button::new("try-on-ask-cancel", "Cancel")
                    .ghost()
                    .on_click({
                        let answer = answer(None);
                        move |window, cx| answer(window, cx)
                    }),
            )
            .action(Button::new("try-on-ask-discard", "Discard").on_click({
                let answer = answer(Some(TryOnAnswer::Discard));
                move |window, cx| answer(window, cx)
            }))
            .action(
                Button::new("try-on-ask-save", "Save")
                    .primary()
                    .disabled(self.busy())
                    .on_click({
                        let answer = answer(Some(TryOnAnswer::Save));
                        move |window, cx| answer(window, cx)
                    }),
            );
        Some(dialog.into_any_element())
    }

    /// « Setups you share or import appear here. » with the two ways to get one.
    pub(super) fn setups_empty_line(
        &self,
        t: &Tokens,
        text: &'static str,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let busy = self.library.is_busy();
        let import = {
            let entity = entity.clone();
            Button::new("empty-setups-import", "Import")
                .small()
                .icon(Icon::Upload)
                .disabled(busy)
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.library_import(LibraryTab::Setups, cx));
                })
        };
        let share = {
            let entity = entity.clone();
            Button::new("empty-setups-share", "Share my desktop")
                .small()
                .ghost()
                .icon(Icon::Download)
                .disabled(busy)
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.library_open_share(cx));
                })
        };
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .min_h(px(44.))
            .px(px(ROW_PAD_X))
            .py(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.colors.text_muted)
                    .child(text),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .child(share)
                    .child(import),
            )
            .into_any_element()
    }

    /// What the sheet of a Setup adds to the generic one: the drawing, wide, in place of the small
    /// square.
    pub(super) fn sheet_setup_picture(&self, t: &Tokens, sheet: &Sheet) -> Option<AnyElement> {
        let Visual::Setup { look, sketch, .. } = &sheet.card.visual else {
            return None;
        };
        Some(setup_mini(
            t,
            look.as_ref(),
            sketch.as_ref(),
            SHEET_PICTURE,
            (SHEET_PICTURE * SCREEN_RATIO).round(),
        ))
    }

    /// The `Share` button of the head of the tab and of the sheet.
    pub(super) fn share_button(&self, id: &'static str, entity: &Entity<Shell>) -> Button {
        let entity = entity.clone();
        Button::new(id, "Share")
            .icon(Icon::Download)
            .disabled(self.library.is_busy())
            .tooltip(
                "Share your saved desktop as a .gloof-setup file: its Theme, Effects and layout. Your unsaved changes are not in it.",
            )
            .on_click(move |_, cx| {
                entity.update(cx, |shell, cx| shell.library_open_share(cx));
            })
    }

    /// « Already in your Setups »: the import the core refused until the user chooses.
    pub(crate) fn render_conflict_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let conflicting = self.library.conflict.as_ref()?;
        let entity = cx.entity();
        let (dismiss, cancel, both, update) = (
            entity.clone(),
            entity.clone(),
            entity.clone(),
            entity.clone(),
        );
        let dialog = Dialog::new("setups-conflict")
            .width(440.)
            .title("Already in your shared desktops")
            .description(conflict_message(&conflicting.text))
            .on_dismiss(move |_: &mut Window, cx: &mut App| {
                dismiss.update(cx, |shell, cx| shell.library_resolve_conflict(None, cx));
            })
            .action(
                Button::new("setups-conflict-cancel", "Cancel")
                    .ghost()
                    .on_click(move |_, cx| {
                        cancel.update(cx, |shell, cx| shell.library_resolve_conflict(None, cx));
                    }),
            )
            .action(
                Button::new("setups-conflict-both", "Keep both").on_click(move |_, cx| {
                    both.update(cx, |shell, cx| {
                        shell.library_resolve_conflict(Some(Conflict::Copy), cx)
                    });
                }),
            )
            .action(
                Button::new("setups-conflict-update", "Update it")
                    .primary()
                    .on_click(move |_, cx| {
                        update.update(cx, |shell, cx| {
                            shell.library_resolve_conflict(Some(Conflict::Update), cx)
                        });
                    }),
            );
        Some(dialog.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conflict_names_the_setup_the_core_named() {
        assert_eq!(
            conflict_message("`Night Harbor` is already in your library: update it or keep both"),
            "“Night Harbor” is already in your shared desktops. Update it with this file, or keep both?"
        );
        assert!(conflict_message("something else").starts_with("This desktop is already"));
    }

    #[test]
    fn the_try_on_waits_for_the_users_own_changes_and_says_how_many() {
        assert_eq!(
            try_on_ask_message("Nord Compact", 1),
            "Trying on Nord Compact starts from your saved desktop. You have 1 change not saved yet: save it or discard it first."
        );
        assert!(
            try_on_ask_message("Nord Compact", 3).contains("3 changes not saved yet: save them")
        );
    }
}
