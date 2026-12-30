//! A shared file double clicked in Explorer: Settings opens on the Library tab of the file
//! (`--open=<path>`, see `launch`) and a dialog says what it is and asks before adding it. `Cancel`
//! leaves the library as it was. Once a Theme is in, `Change Theme` opens on it and the desktop
//! previews it, so that `Apply` or `Cancel` decides; an Effect or a shared desktop opens its sheet,
//! which has its own `Apply` or `Try on`.

use std::path::PathBuf;

use gpui::{AnyElement, App, Context, IntoElement, Window};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::dialog::Dialog;
use loof_settings_model::catalog::tab_route;
use loof_settings_model::route::LibraryTab;

use super::files;
use crate::app::Shell;

/// The width of the dialog.
const WIDTH: f32 = 440.;

/// The file waiting for the user's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileOffer {
    pub(crate) tab: LibraryTab,
    pub(crate) path: PathBuf,
}

/// The words of the dialog for a kind of file: its title, the verb of its main button.
fn wording(tab: LibraryTab) -> (&'static str, &'static str) {
    match tab {
        LibraryTab::Effects => ("Install this Effect?", "Install"),
        LibraryTab::Setups => ("Add this shared desktop?", "Add"),
        _ => ("Import this Theme?", "Import"),
    }
}

/// What the dialog says of the file.
fn description(tab: LibraryTab, file: &str) -> String {
    let then = match tab {
        LibraryTab::Themes | LibraryTab::Layers => "Once it’s in, your desktop previews it.",
        LibraryTab::Setups => "Nothing changes on your desktop until you try it on.",
        _ => "Nothing changes on your desktop until you apply it.",
    };
    format!("“{file}” goes to your library. {then}")
}

impl Shell {
    /// A double clicked file: the Library tab it belongs to, and the dialog that asks.
    pub(crate) fn library_offer_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(tab) = files::opened_tab(&path) else {
            return;
        };
        self.library.file_offer = Some(FileOffer { tab, path });
        self.navigate(tab_route(tab), cx);
        cx.notify();
    }

    /// `Import`: the Library's own import of the file. A Theme is previewed once it is in.
    fn library_accept_file(&mut self, cx: &mut Context<Self>) {
        let Some(offer) = self.library.file_offer.take() else {
            return;
        };
        self.library.preview_import = matches!(offer.tab, LibraryTab::Themes);
        self.library_import_path(offer.tab, &offer.path, cx);
        if !self.library.is_busy() {
            // Refused before any call (unreadable, too large): its message says why.
            self.library.preview_import = false;
        }
        cx.notify();
    }

    pub(crate) fn library_decline_file(&mut self, cx: &mut Context<Self>) {
        if self.library.file_offer.take().is_some() {
            cx.notify();
        }
    }

    /// The imported Theme opens in `Change Theme`, previewed on the desktop.
    pub(crate) fn library_preview_imported(
        &mut self,
        done_select: Option<&(LibraryTab, String)>,
    ) -> Option<String> {
        if !std::mem::take(&mut self.library.preview_import) {
            return None;
        }
        done_select
            .filter(|(tab, _)| *tab == LibraryTab::Themes)
            .map(|(_, id)| id.clone())
    }

    /// The dialog over the Library, while a double clicked file waits.
    pub(crate) fn render_file_offer_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let offer = self.library.file_offer.as_ref()?;
        let (title, verb) = wording(offer.tab);
        let entity = cx.entity();
        let (dismiss, cancel, accept) = (entity.clone(), entity.clone(), entity);
        let dialog = Dialog::new("library-file-offer")
            .width(WIDTH)
            .title(title)
            .description(description(offer.tab, &files::file_name(&offer.path)))
            .on_dismiss(move |_: &mut Window, cx: &mut App| {
                dismiss.update(cx, |shell, cx| shell.library_decline_file(cx));
            })
            .action(
                Button::new("library-file-offer-cancel", "Cancel")
                    .ghost()
                    .on_click(move |_, cx| {
                        cancel.update(cx, |shell, cx| shell.library_decline_file(cx));
                    }),
            )
            .action(
                Button::new("library-file-offer-accept", verb)
                    .primary()
                    .disabled(self.library.is_busy())
                    .on_click(move |_, cx| {
                        accept.update(cx, |shell, cx| shell.library_accept_file(cx));
                    }),
            );
        Some(dialog.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dialog_names_the_file_and_what_follows() {
        assert_eq!(
            wording(LibraryTab::Themes),
            ("Import this Theme?", "Import")
        );
        assert_eq!(wording(LibraryTab::Setups).1, "Add");
        let text = description(LibraryTab::Themes, "Nord.gloof-theme");
        assert!(
            text.starts_with("“Nord.gloof-theme” goes to your library."),
            "{text}"
        );
        assert!(text.contains("previews it"), "{text}");
        assert!(description(LibraryTab::Effects, "a").contains("until you apply it"));
    }
}
