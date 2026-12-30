//! `Your changes` in the window: a Theme chosen in the gallery, the `Reset` sheet of
//! `System` and of `Your changes`, and the gestures of a line of `Your changes` in `All settings`
//! (`Reset`, a click that goes to the setting). What counts as a change and the resets are the
//! model's ([`loof_settings_model::your_changes`]).
//!
//! ```text
//! Reset                                                the sheet of `Reset`
//!   (o) Appearance   The Nord theme as it ships, …
//!   ( ) Everything   Back to how gloof was installed: …
//!                                   [Cancel] [Show the result]
//! ```
//!
//! Every answer goes to the unsaved changes: `Save` keeps it, `Discard` takes it back.

use gpui::{AnyElement, Context, IntoElement, Window, div, prelude::*, px};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::choice_cards::{Choice, ChoiceCards};
use loof_gpui_kit::dialog::Dialog;
use loof_gpui_kit::toast::ToastKind;
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::your_changes::{Change, RESET_SHEET_TEXT, ResetChoice, ResetRefused};

use serde_json::{Value, json};

use crate::app::Shell;

/// What the window keeps of `Your changes` between two frames: the sheet while it is open.
#[derive(Debug, Default)]
pub struct YourChangesUi {
    /// The `Reset` sheet, on its choice.
    reset: Option<ResetChoice>,
    /// `Everything` asked the core for the configuration it ships.
    asking: bool,
}

/// What the toast says after a reset: nothing is lost yet.
const RESET_DONE: &str = "This is the reset. Save keeps it, Discard brings everything back.";

impl Shell {
    /// The `Reset` sheet of `Your changes` is open: a modal, behind which `Previous` does nothing.
    pub(crate) fn your_changes_reset_is_open(&self) -> bool {
        self.your_changes_ui.reset.is_some()
    }

    // -- A Theme of the gallery -------------------------------------------------------------------

    /// A click on a Theme of the gallery: it is previewed at once, as an unsaved change; `Save` keeps
    /// it.
    pub(crate) fn theme_choose(&mut self, theme: &str, cx: &mut Context<Self>) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        self.theme_set_base(theme, cx);
    }
    // -- `Reset` ---------------------------------------------------------------------------------

    /// `System › Reset` and `Your changes › Reset everything`: the sheet opens on `Appearance`.
    pub(crate) fn open_reset_sheet(&mut self, cx: &mut Context<Self>) {
        self.your_changes_ui.reset = Some(ResetChoice::Appearance);
        cx.notify();
    }

    fn close_reset_sheet(&mut self, cx: &mut Context<Self>) {
        if self.your_changes_ui.reset.take().is_some() {
            cx.notify();
        }
    }

    /// `Show the result`: the choice goes to the unsaved changes. `Everything` asks the core for the
    /// configuration it ships first.
    fn reset_show(&mut self, cx: &mut Context<Self>) {
        let Some(choice) = self.your_changes_ui.reset.take() else {
            return;
        };
        match choice {
            ResetChoice::Appearance => {
                let outcome = self.settings.reset_appearance();
                self.reset_done(outcome, cx);
            }
            ResetChoice::Everything => {
                if self.your_changes_ui.asking || crate::inert::is_on() {
                    return;
                }
                self.your_changes_ui.asking = true;
                let call = self
                    .client
                    .call(loof_ipc::settings::method::LAYOUT_DEFAULT, json!({}));
                cx.spawn(async move |this, cx| {
                    let outcome = call.await;
                    let _ = this.update(cx, |shell, cx| {
                        shell.your_changes_ui.asking = false;
                        let shipped = outcome
                            .ok()
                            .and_then(|answer| answer.get("config").cloned())
                            .filter(Value::is_object);
                        match shipped {
                            Some(shipped) => {
                                let outcome = shell.settings.reset_everything(&shipped);
                                shell.reset_done(outcome, cx);
                            }
                            None => shell.toast(
                                ToastKind::Error,
                                "The settings gloof ships could not be read. Nothing changed.",
                                cx,
                            ),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn reset_done(&mut self, outcome: Result<(), ResetRefused>, cx: &mut Context<Self>) {
        match outcome {
            Ok(()) => {
                self.changed(cx);
                self.toast(ToastKind::Info, RESET_DONE, cx);
            }
            Err(refused) => self.toast(ToastKind::Warning, refused.words(), cx),
        }
    }

    /// The sheet, over the whole window while it is open.
    pub(crate) fn render_reset_sheet(
        &mut self,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let choice = self.your_changes_ui.reset?;
        let entity = cx.entity();
        let changes = self.your_changes();
        let (theme, shipped) = (changes.theme_name.clone(), changes.theme_shipped);
        let theme = if theme.is_empty() {
            "current".to_owned()
        } else {
            theme
        };
        let pick = entity.clone();
        let cards = ChoiceCards::new("reset-choice")
            .choices(
                [ResetChoice::Appearance, ResetChoice::Everything].map(|choice| {
                    Choice::new(choice.title(), choice.title())
                        .description(choice.sentence(&theme, shipped))
                }),
            )
            .selected(choice.title())
            .on_select(move |id, _, cx| {
                let choice = if id.as_ref() == ResetChoice::Everything.title() {
                    ResetChoice::Everything
                } else {
                    ResetChoice::Appearance
                };
                pick.update(cx, |shell, cx| {
                    shell.your_changes_ui.reset = Some(choice);
                    cx.notify();
                });
            });
        let (close, cancel, show) = (entity.clone(), entity.clone(), entity);
        let dialog = Dialog::new("reset-sheet")
            .title("Reset")
            .description(RESET_SHEET_TEXT)
            .on_dismiss(move |_, cx| close.update(cx, |shell, cx| shell.close_reset_sheet(cx)))
            .child(div().pt(px(t.spacing.xs)).child(cards))
            .action(
                Button::new("reset-cancel", "Cancel").on_click(move |_, cx| {
                    cancel.update(cx, |shell, cx| shell.close_reset_sheet(cx));
                }),
            )
            .action(
                Button::new("reset-show", "Show the result")
                    .primary()
                    .on_click(move |_, cx| show.update(cx, |shell, cx| shell.reset_show(cx))),
            );
        Some(dialog.into_any_element())
    }

    // -- A line of `Your changes` -----------------------------------------------------------------

    /// `Reset` on a line: back to what gloof ships at its place, as an unsaved change.
    pub(crate) fn your_change_reset(&mut self, change: &Change, cx: &mut Context<Self>) {
        match self.settings.reset_change(&change.place) {
            Ok(()) => self.changed(cx),
            Err(refused) => self.toast(ToastKind::Warning, refused.words(), cx),
        }
    }

    /// A click on a line: the setting on its page.
    pub(crate) fn your_change_open(
        &mut self,
        change: &Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (selection, section) = change.destination();
        let object = selection.object().clone();
        self.open_carve(selection, window, cx);
        match (&change.place, section) {
            (_, Some(section)) => self.page_reveal(&object, &section),
            (loof_settings_model::your_changes::Place::Theme { .. }, None) => {
                self.look_open_every(&change.setting, Some(&change.id), cx);
            }
            _ => self.page_reveal_param(&change.id),
        }
        cx.notify();
    }
}
