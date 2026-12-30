//! Immediate Library actions: import, export, duplicate, delete, restore
//! a package. They apply right away, **outside the draft**: neither Save nor Discard changes
//! anything about them, and their confirmation says so.
//!
//! The model produces requests and consumes responses, with no network:
//!
//! 1. [`SettingsModel::package_request`] builds the request for a [`PackageAction`], or refuses it
//!    ([`Refused`]) when the state blocks it (package in use, document modified…);
//! 2. the view sends it to the core;
//! 3. [`SettingsModel::apply_package_response`] adopts the response (`appearance`, `effects`,
//!    `modules` projection and registry) **without touching drafts in progress**, and returns
//!    either the next step ([`PackageOutcome::Next`]: importing an Effect first goes through
//!    `settings.effect.inspect`), or what has to be shown ([`Done`]).
//!
//! Mapping to the core:
//!
//! | Action | Request |
//! | --- | --- |
//! | Duplicate, delete, export, import a Theme | `settings.theme.duplicate`, `.delete`, `.export`, `.import` |
//! | Restore the original preset | `settings.theme.restore` |
//! | Bring back the shipped Themes or layers that were removed | `settings.theme.bring_back` |
//! | Import an Effect | `settings.effect.inspect`, then `settings.save` (`effects.imports`) |
//! | Export, duplicate an imported Effect | `settings.effect.export`, `settings.effect.duplicate` |
//! | Delete an Effect | `settings.save` (`effects.deletions`) |
//! | Import, delete a Module | `settings.module.import`, `settings.module.delete` |
//! | Import a Setup | `settings.setup.import` (its Themes and Effects are installed with it) |
//! | Share (export) the saved desktop as a Setup | `settings.setup.export` |
//! | Delete a Setup | `settings.setup.delete` |
//!
//! Reading an archive before importing it (`settings.setup.inspect`) is not a lifecycle action, it
//! writes nothing: see [`crate::setup::inspect_archive_request`].
//!
//! Importing a Module restarts nothing: the Module is available at the
//! next restart; placing it in an object, then saving, restarts.

use serde_json::Value;

use crate::route::LibraryTab;
use crate::save::SaveRequest;

/// A package lifecycle gesture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackageAction {
    DuplicateTheme {
        id: String,
        name: String,
        /// The copy's own description; `None` keeps the source's.
        description: Option<String>,
    },
    DeleteTheme {
        id: String,
    },
    ExportTheme {
        id: String,
    },
    /// `content`: the TOML text of the Theme file.
    ImportTheme {
        content: String,
    },
    /// Restores the original preset of a bundled Theme.
    RestoreTheme {
        id: String,
    },
    /// `Bring them back`: reinstalls the shipped Themes (`layers` false) or layers the
    /// user removed, as gloof ships them.
    BringBack {
        layers: bool,
    },
    ImportEffect {
        filename: String,
        archive_base64: String,
    },
    DeleteEffect {
        id: String,
    },
    /// The package as a `.gloof-effect` archive.
    ExportEffect {
        id: String,
    },
    /// A new package copied from this one, named `name`, assigned nowhere.
    DuplicateEffect {
        id: String,
        name: String,
    },
    ImportModule {
        filename: String,
        archive_base64: String,
    },
    DeleteModule {
        id: String,
    },
    /// A `.gloof-setup` archive into the library, with the Themes and Effects it embeds. It does
    /// not change the desktop: that is Try on, a draft.
    ImportSetup(loof_ipc::setup::ImportParams),
    /// `Share`: the **saved** desktop (never the drafts) as a `.gloof-setup` archive.
    ExportSetup(loof_ipc::setup::ExportParams),
    DeleteSetup {
        id: String,
    },
}

impl PackageAction {
    /// The Library tab the gesture concerns.
    pub fn tab(&self) -> LibraryTab {
        match self {
            Self::DuplicateTheme { .. }
            | Self::DeleteTheme { .. }
            | Self::ExportTheme { .. }
            | Self::ImportTheme { .. }
            | Self::RestoreTheme { .. } => LibraryTab::Themes,
            Self::BringBack { layers: true } => LibraryTab::Layers,
            Self::BringBack { layers: false } => LibraryTab::Themes,
            Self::ImportEffect { .. }
            | Self::DeleteEffect { .. }
            | Self::ExportEffect { .. }
            | Self::DuplicateEffect { .. } => LibraryTab::Effects,
            Self::ImportModule { .. } | Self::DeleteModule { .. } => LibraryTab::Modules,
            Self::ImportSetup(_) | Self::ExportSetup(_) | Self::DeleteSetup { .. } => {
                LibraryTab::Setups
            }
        }
    }
}

/// The steps of an action: most have only one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    Plain,
    /// Importing an Effect: `settings.effect.inspect` checks the archive and gives its identity.
    EffectInspect {
        filename: String,
        archive_base64: String,
    },
    /// The save that installs or removes Effect packages.
    EffectSave {
        request: Box<SaveRequest>,
        effect_name: String,
        deleted: Vec<String>,
    },
}

/// A request to the core, with a memory of what to do with its response.
#[derive(Clone, Debug, PartialEq)]
pub struct PackageRequest {
    pub(crate) method: &'static str,
    pub(crate) params: Value,
    pub(crate) action: PackageAction,
    pub(crate) step: Step,
}

impl PackageRequest {
    pub fn method(&self) -> &'static str {
        self.method
    }

    pub fn params(&self) -> &Value {
        &self.params
    }

    pub fn action(&self) -> &PackageAction {
        &self.action
    }
}

/// The state prevents the action before any call: the reason is shown as is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// The core answered, but not with a usable success.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageError(pub String);

impl std::fmt::Display for PackageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for PackageError {}

/// A file to write for an export: the text of a Theme, the archive of an Effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportFile {
    pub filename: String,
    pub content: Vec<u8>,
}

/// The action is finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    /// The confirmation to show: it announces that the action is immediate, outside the draft.
    pub message: String,
    /// The item to select in the Library (the copy, the imported Theme).
    pub select: Option<(LibraryTab, String)>,
    /// The deleted item: the sheet that showed it closes.
    pub removed: Option<(LibraryTab, String)>,
    /// The file to write (export); the message then completes it with its path.
    pub export: Option<ExportFile>,
    /// What an import could not translate; to be shown as a warning.
    pub warnings: Vec<String>,
}

impl Done {
    pub(crate) fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            select: None,
            removed: None,
            export: None,
            warnings: Vec::new(),
        }
    }
}

/// What follows a core response.
#[derive(Clone, Debug, PartialEq)]
pub enum PackageOutcome {
    /// A second request is needed (importing an Effect).
    Next(PackageRequest),
    Done(Done),
}

/// The reminder that every confirmation of an immediate action carries.
pub const IMMEDIATE: &str =
    "Applied immediately: no Save needed, and your unsaved changes are untouched.";

/// What an installed Module does today: nothing on screen. The GPUI host does not run
/// installable Modules before the Modules SDK.
pub const INSTALLED_MODULE_NOTICE: &str = "It is stored, but gloof cannot display installed Modules yet, so it will not appear in a Bar or a Dock until the Modules SDK is available.";

/// The name proposed for the copy of a Theme.
pub fn copy_name(source: &str) -> String {
    let name = format!("{source} copy");
    // The core limits the name to 80 characters.
    name.chars().take(80).collect()
}

/// Standard Base64 with padding (RFC 4648), for package archives: the protocol receives them as
/// `archive_base64`.
pub fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let word = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(ALPHABET[(word >> 18) as usize & 63]));
        out.push(char::from(ALPHABET[(word >> 12) as usize & 63]));
        out.push(if chunk.len() > 1 {
            char::from(ALPHABET[(word >> 6) as usize & 63])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(ALPHABET[word as usize & 63])
        } else {
            '='
        });
    }
    out
}

/// Standard Base64 decoding (RFC 4648, padding required, whitespace rejected): the archive of an
/// exported Effect arrives as `archive_base64`. `None` if the text is not Base64.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some(u32::from(byte - b'A')),
            b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let chunks = bytes.len() / 4;
    for (position, chunk) in bytes.chunks(4).enumerate() {
        let padding = chunk.iter().rev().take_while(|byte| **byte == b'=').count();
        if padding > 2 || (padding > 0 && position + 1 != chunks) {
            return None;
        }
        let mut word = 0u32;
        for byte in &chunk[..4 - padding] {
            word = (word << 6) | value(*byte)?;
        }
        word <<= 6 * padding as u32;
        let decoded = [(word >> 16) as u8, (word >> 8) as u8, word as u8];
        out.extend_from_slice(&decoded[..3 - padding]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decoding_reverses_the_encoding_and_refuses_anything_else() {
        for sample in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"fooba",
            b"foobar",
            &[0xfb, 0xff, 0xfe, 0x00, 0x01],
        ] {
            assert_eq!(
                base64_decode(&base64_encode(sample)).as_deref(),
                Some(sample)
            );
        }
        assert_eq!(base64_decode("Zm9v YmFy"), None);
        assert_eq!(base64_decode("Zm9"), None);
        assert_eq!(base64_decode("Zg==Zg=="), None);
        assert_eq!(base64_decode("Z==="), None);
        assert_eq!(base64_decode("Zm9-"), None);
    }

    #[test]
    fn base64_matches_the_rfc_4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(&[0xfb, 0xff, 0xfe]), "+//+");
    }

    #[test]
    fn a_copy_name_is_bounded_to_the_core_limit() {
        assert_eq!(copy_name("Gloof"), "Gloof copy");
        assert_eq!(copy_name(&"x".repeat(200)).chars().count(), 80);
    }
}
