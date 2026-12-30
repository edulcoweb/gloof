//! What Settings knows about the installed Themes: the `appearance` projection of the core
//! snapshot.
//!
//! Read-only. The library describes the installable documents (base Themes and layers) and
//! the active composition; it carries no draft. The types only take the fields
//! the model uses, the rest of the JSON is ignored.

use serde::Deserialize;

use crate::engine::Values;

/// An installed Theme: a base Theme or a sparse layer.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ThemeEntry {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// `"layer"` for a layer; any other value, or none, is a base Theme.
    pub kind: Option<String>,
    pub revision: Option<String>,
    pub values: Values,
    /// The fallback Theme (`gloof`): there is always one, so it is never deleted, and it keeps its
    /// name. Its document is the user's to edit like any other.
    pub undeletable: bool,
    pub deletable: bool,
    /// Version and author of the package (Library cards).
    pub version: Option<String>,
    /// For a shipped Theme or layer, the gloof release that shipped what the user accepted last:
    /// the version it shows, in place of [`Self::version`], which never changes. See
    /// [`ThemeEntry::shown_version`].
    pub shipped_in: Option<String>,
    pub author: Option<String>,
    /// Where the Theme comes from: `bundled`, `duplicate`, `import`…
    pub provenance: Option<Provenance>,
    /// The original preset of a bundled Theme, which "Restore original" restores.
    pub original: Option<Original>,
    /// The document of a shipped Theme or layer the user accepted last, when it is not
    /// [`Self::original`]: an update waits. See [`ThemeEntry::shipped_reference`].
    pub reference: Option<Values>,
    /// The update of a shipped Theme or layer that waits for an answer.
    pub update: Option<ThemeUpdate>,
    /// The state from before the last saved update, while `Go back` can bring it back.
    pub before: Option<BeforeUpdate>,
}

/// What the core keeps from before the last saved update of a shipped Theme or layer.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BeforeUpdate {
    /// The day it was saved, `YYYY-MM-DD`.
    pub date: String,
    pub from: String,
    pub to: String,
    /// The gloof release that shipped what the update took; none in the files of earlier
    /// builds.
    pub shipped_in: Option<String>,
    /// The values of the document before the update.
    pub values: Values,
}

/// A setting of the user's that the update does not touch (`None`: the user removed the key).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UpdateMine {
    pub key: String,
    pub value: Option<String>,
}

/// An update to a shipped Theme or layer: the version the user has accepted last, the one gloof ships
/// now, what it changes and what it leaves to the user.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ThemeUpdate {
    /// The versions of the documents, which never change for what gloof ships: not shown.
    pub from: String,
    pub to: String,
    /// The gloof release that ships the update, none until one is packaged.
    pub shipped_in: Option<String>,
    /// The settings the update changes, and the user did not touch.
    pub changes: Vec<UpdateChange>,
    /// The settings the user changed, and gloof touched too: the update leaves them.
    pub kept: Vec<UpdateKept>,
    /// The settings the user changed that gloof does not touch.
    pub mine: Vec<UpdateMine>,
}

/// A setting the update changes: its value before and after (`None`: not set).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UpdateChange {
    pub key: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// A setting the user changed that the update leaves: the user's value, and the one gloof proposes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UpdateKept {
    pub key: String,
    pub yours: Option<String>,
    pub proposed: Option<String>,
}

/// A shipped Theme or layer the user removed, which `Bring them back` reinstalls.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct RemovedEntry {
    pub id: String,
    pub name: String,
}

/// What the user removed of what gloof ships.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ShippedRemoved {
    pub themes: Vec<RemovedEntry>,
    pub layers: Vec<RemovedEntry>,
}

/// The provenance of a Theme (`provenance` of the core snapshot).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Provenance {
    pub source: String,
    /// The Theme this one is a copy of, the imported file…
    pub item: Option<String>,
}

/// The factory preset of a bundled Theme (additive `original` projection).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Original {
    pub name: String,
    pub description: Option<String>,
    pub values: Values,
}

impl ThemeEntry {
    pub fn is_layer(&self) -> bool {
        self.kind.as_deref() == Some("layer")
    }

    /// The Theme or layer ships with gloof (provenance `bundled`).
    pub fn is_shipped(&self) -> bool {
        self.provenance
            .as_ref()
            .is_some_and(|provenance| provenance.source == "bundled")
    }

    /// The version the page shows, never empty: the gloof release of a shipped Theme, the
    /// author's version of any other.
    pub fn shown_version(&self) -> Option<&str> {
        if self.is_shipped() {
            self.shipped_in.as_deref()
        } else {
            self.version.as_deref()
        }
        .filter(|version| !version.is_empty())
    }

    /// What gloof ships for this document, as `Your changes` compares with it: the document
    /// accepted last while an update waits, else the one gloof ships now. `None` for a document gloof
    /// does not ship (a copy, an import, a layer the user made): it has no « as it ships ».
    pub fn shipped_reference(&self) -> Option<&Values> {
        if !self.is_shipped() {
            return None;
        }
        self.reference
            .as_ref()
            .or_else(|| self.original.as_ref().map(|original| &original.values))
    }
}

/// An entry of the composed stack, in application order (`base` first, then the layers).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StackEntry {
    /// `"base"` or `"layer"`.
    pub kind: String,
    pub id: String,
    pub name: String,
    pub values: Values,
}

/// The Theme library and the active composition.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ThemeLibrary {
    /// The active base Theme.
    pub active_theme: Option<String>,
    /// The active layers, in application order (the last wins).
    pub active_layers: Vec<String>,
    /// Where the targeted layers apply; a layer that is not here applies everywhere.
    /// A layer that is turned off keeps its entry.
    pub layer_targets: std::collections::BTreeMap<String, Vec<String>>,
    pub themes: Vec<ThemeEntry>,
    /// The shipped Themes and layers the user removed, which `Bring them back` reinstalls.
    pub shipped_removed: ShippedRemoved,
    pub stack: Vec<StackEntry>,
    /// The values of the active composition, merged.
    pub composed_values: Option<Values>,
}

impl ThemeLibrary {
    pub fn theme(&self, id: &str) -> Option<&ThemeEntry> {
        self.themes.iter().find(|theme| theme.id == id)
    }

    pub fn theme_mut(&mut self, id: &str) -> Option<&mut ThemeEntry> {
        self.themes.iter_mut().find(|theme| theme.id == id)
    }

    /// The active base Theme (`activeTheme()` of the JS: a layer is never one).
    pub fn active_base(&self) -> Option<&ThemeEntry> {
        let active = self.active_theme.as_deref()?;
        self.themes
            .iter()
            .find(|theme| theme.id == active && !theme.is_layer())
    }
}

/// The `appearance` projection of a `SettingsSnapshot`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AppearanceSnapshot {
    pub available: bool,
    pub reason: Option<String>,
    pub revision: Option<String>,
    /// The values of the active Theme, when the library is unavailable.
    pub values: Values,
    pub library: Option<ThemeLibrary>,
    pub library_error: Option<String>,
    /// Material compatibility on this machine; absent from an old core.
    pub material_support: Option<crate::material_support::MaterialSupport>,
}
