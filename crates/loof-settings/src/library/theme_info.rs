//! The name and the description of a Theme, in one small dialog shared by the Theme page and the
//! Library: `Rename` opens it on a Theme, `Duplicate` opens it to name the copy before it is
//! made. Nobody is taken to another page to change two words.
//!
//! - **Rename** writes the Theme draft, like any change: `Save` keeps the new words, `Discard`
//!   gives the old ones back. While another document has unsaved changes it only reads, and says
//!   why; the fallback Theme keeps its name, only its description changes.
//! - **Duplicate** proposes "<name> copy" and the source's description; its button makes the copy
//!   at once (an immediate Library action). From the Theme page, the dialog that follows offers
//!   to use the copy now (`Use it`, `Not now`).

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement, Styled, Window,
    div, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::dialog::Dialog;
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::tokens::tokens;
use loof_settings_model::catalog::actions::{PackageAction, copy_name};
use loof_settings_model::drafts::{THEME_DESCRIPTION_MAX, THEME_NAME_MAX};

use super::actions::ExportTarget;
use crate::app::Shell;

/// The width of the dialog.
const WIDTH: f32 = 440.;

/// What the dialog is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    Rename,
    /// `offer`: once the copy is made, ask whether to use it now (the Theme page).
    Duplicate {
        offer: bool,
    },
}

/// The dialog, while it is open.
pub(crate) struct ThemeInfo {
    /// The Theme renamed, or the source of the copy.
    theme: String,
    purpose: Purpose,
    name: Entity<TextInput>,
    description: Entity<TextInput>,
    /// The fallback Theme keeps its name.
    name_fixed: bool,
}

/// The words of the dialog: its title, the label of its main button.
fn wording(purpose: Purpose) -> (&'static str, &'static str) {
    match purpose {
        Purpose::Rename => ("Rename Theme", "Done"),
        Purpose::Duplicate { .. } => ("Duplicate Theme", "Duplicate"),
    }
}

/// What the dialog says under its title.
fn explanation(purpose: Purpose) -> &'static str {
    match purpose {
        Purpose::Rename => "Save keeps the new name and description.",
        Purpose::Duplicate { .. } => "The copy is made at once, fully editable.",
    }
}

/// A name is needed: the core refuses an empty one.
fn can_confirm(name: &str, locked: bool) -> bool {
    !locked && !name.trim().is_empty()
}

impl Shell {
    /// `Rename` on the Theme page or on a Theme's sheet in the Library.
    pub(crate) fn theme_info_rename(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(details) = self.settings.theme_details(id) else {
            return;
        };
        self.theme_info_open(
            id,
            Purpose::Rename,
            &details.name,
            &details.description,
            details.name_fixed,
            cx,
        );
    }

    /// `Duplicate`: the copy is named first.
    pub(crate) fn theme_info_duplicate(&mut self, id: &str, offer: bool, cx: &mut Context<Self>) {
        if self.library.is_busy() || self.refuse_while_trying_on(cx) {
            return;
        }
        let Some(details) = self.settings.theme_details(id) else {
            return;
        };
        let name = copy_name(&details.name);
        self.theme_info_open(
            id,
            Purpose::Duplicate { offer },
            &name,
            &details.description,
            false,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn theme_info_open(
        &mut self,
        id: &str,
        purpose: Purpose,
        name: &str,
        description: &str,
        name_fixed: bool,
        cx: &mut Context<Self>,
    ) {
        let name_input = cx.new(|cx| {
            let mut input = TextInput::new(cx)
                .with_max_chars(THEME_NAME_MAX)
                .with_value(name);
            input.set_read_only(name_fixed, cx);
            input
        });
        let description_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_max_chars(THEME_DESCRIPTION_MAX)
                .with_placeholder("Optional")
                .with_value(description)
        });
        // Typing repaints the dialog: its button follows the name.
        for input in [&name_input, &description_input] {
            cx.subscribe(input, |_, _, event: &TextInputEvent, cx| {
                if matches!(event, TextInputEvent::Changed) {
                    cx.notify();
                }
            })
            .detach();
        }
        // The first field takes the keyboard; a button's handler holds no window, a task does.
        let focused = if name_fixed {
            description_input.clone()
        } else {
            name_input.clone()
        };
        if let Some(handle) = self.window.downcast::<Shell>() {
            cx.spawn(async move |_, cx| {
                let _ = handle.update(cx, |_, window, cx| focused.read(cx).focus(window));
            })
            .detach();
        }
        self.library.theme_info = Some(ThemeInfo {
            theme: id.to_owned(),
            purpose,
            name: name_input,
            description: description_input,
            name_fixed,
        });
        cx.notify();
    }

    /// `Cancel`, Escape or the scrim: nothing changes.
    pub(crate) fn theme_info_cancel(&mut self, cx: &mut Context<Self>) {
        if self.library.theme_info.take().is_some() {
            cx.notify();
        }
    }

    /// Another document has unsaved changes, or a Setup is tried on: a rename waits.
    fn theme_info_locked(&self, info: &ThemeInfo) -> bool {
        if info.purpose != Purpose::Rename {
            return false;
        }
        let theme = self.settings.theme();
        (theme.is_dirty() && theme.document_id() != Some(info.theme.as_str()))
            || self.settings.trying_on().is_some()
    }

    fn theme_info_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(info) = self.library.theme_info.take() else {
            return;
        };
        let name = info.name.read(cx).value().trim().to_owned();
        let description = info.description.read(cx).value().trim().to_owned();
        match info.purpose {
            Purpose::Rename => {
                use loof_settings_model::state::ThemeDetailsError;
                let Some(before) = self.settings.theme_details(&info.theme) else {
                    return;
                };
                match self.settings.theme_details_mut(&info.theme) {
                    Ok(draft) => {
                        if !info.name_fixed && name != before.name {
                            draft.set_name(name);
                        }
                        if description != before.description {
                            draft.set_description(description);
                        }
                    }
                    Err(ThemeDetailsError::Open(reason)) => {
                        eprintln!("[loof-settings] rename refused: {reason:?}");
                    }
                }
                self.changed(cx);
            }
            Purpose::Duplicate { offer } => {
                self.library.offer_copy = offer;
                self.library_run(
                    PackageAction::DuplicateTheme {
                        id: info.theme,
                        name,
                        description: Some(description),
                    },
                    ExportTarget::None,
                    cx,
                );
                if !self.library.is_busy() {
                    // Refused before any call: nothing will come back to offer.
                    self.library.offer_copy = false;
                }
            }
        }
        cx.notify();
    }

    /// The dialog, wherever it was opened from.
    pub(crate) fn render_theme_info_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let info = self.library.theme_info.as_ref()?;
        let t = tokens(cx);
        let (title, verb) = wording(info.purpose);
        let locked = self.theme_info_locked(info);
        let ready = can_confirm(info.name.read(cx).value(), locked);
        let entity = cx.entity();
        let (dismiss, cancel, confirm) = (entity.clone(), entity.clone(), entity);
        let field = |label: &'static str, input: &Entity<TextInput>| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(t.typography.small))
                        .text_color(t.colors.text_muted)
                        .child(label),
                )
                .child(input.clone())
        };
        let mut body = div().flex().flex_col().gap(px(t.spacing.md));
        if !info.name_fixed {
            body = body.child(field("Name", &info.name));
        }
        body = body.child(field("Description", &info.description));
        if locked {
            body = body.child(
                div()
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text_muted)
                    .child("Save or discard your changes to rename another Theme."),
            );
        }
        let dialog = Dialog::new("theme-info")
            .width(WIDTH)
            .title(title)
            .description(explanation(info.purpose))
            .dismiss_on_scrim(true)
            .on_dismiss(move |_: &mut Window, cx: &mut App| {
                dismiss.update(cx, |shell, cx| shell.theme_info_cancel(cx));
            })
            .child(body)
            .action(div().flex_1())
            .action(
                Button::new("theme-info-cancel", "Cancel")
                    .small()
                    .ghost()
                    .on_click(move |_, cx| {
                        cancel.update(cx, |shell, cx| shell.theme_info_cancel(cx));
                    }),
            )
            .action(
                Button::new("theme-info-confirm", verb)
                    .small()
                    .primary()
                    .disabled(!ready || self.library.is_busy())
                    .on_click(move |_, cx| {
                        confirm.update(cx, |shell, cx| shell.theme_info_confirm(cx));
                    }),
            );
        Some(dialog.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_writes_the_draft_and_duplicate_makes_the_copy() {
        assert_eq!(wording(Purpose::Rename), ("Rename Theme", "Done"));
        assert_eq!(wording(Purpose::Duplicate { offer: true }).1, "Duplicate");
        assert!(explanation(Purpose::Rename).starts_with("Save keeps"));
    }

    #[test]
    fn a_name_is_needed_and_a_locked_rename_waits() {
        assert!(can_confirm("Fjord", false));
        assert!(!can_confirm("   ", false));
        assert!(!can_confirm("Fjord", true));
    }
}
