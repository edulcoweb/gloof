//! The name and the description of a Theme (the "details" of a Theme document), written from its
//! sheet in the Library.
//!
//! They are not settings of the Theme: no row of Carve holds them. They are the Theme draft's own
//! fields, so the one Save carries them and its recap says them (`Theme name: A → B`). The sheet can
//! name any Theme (the fallback one keeps its name): the document is opened for the first word typed, and refused
//! while another document has unsaved changes (the same refusal as `open_document`).

use super::{OpenDocumentError, SettingsModel};
use crate::drafts::ThemeDraft;

/// What the sheet of a Theme shows of it to name and describe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeDetails {
    pub name: String,
    pub description: String,
    /// The fallback Theme keeps its name: there is no field for it.
    pub name_fixed: bool,
}

/// Why the details of a Theme cannot be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeDetailsError {
    /// The document does not open (another one has unsaved changes, or it is unknown).
    Open(OpenDocumentError),
}

impl SettingsModel {
    /// The details of a Theme as the sheet shows them: those of the draft while that document is the
    /// one being modified, those of the library otherwise. `None` for a Theme the library does not
    /// hold.
    pub fn theme_details(&self, theme_id: &str) -> Option<ThemeDetails> {
        let entry = self.library.as_ref()?.theme(theme_id)?;
        let (name, description) = if self.theme.document_id() == Some(theme_id) {
            (self.theme.name(), self.theme.description())
        } else {
            (
                entry.name.as_str(),
                entry.description.as_deref().unwrap_or_default(),
            )
        };
        Some(ThemeDetails {
            name: name.to_owned(),
            description: description.to_owned(),
            name_fixed: entry.undeletable,
        })
    }

    /// The draft of a Theme to write its name or its description in: the document is opened first.
    /// The fallback Theme has a description to write, not a name ([`ThemeDetails::name_fixed`]): the
    /// sheet does not offer the field, and the core refuses the rename.
    pub fn theme_details_mut(
        &mut self,
        theme_id: &str,
    ) -> Result<&mut ThemeDraft, ThemeDetailsError> {
        self.open_document(theme_id)
            .map_err(ThemeDetailsError::Open)?;
        Ok(&mut self.theme)
    }
}
