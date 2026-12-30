use std::{borrow::Borrow, fmt};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// Maximum length of a public surface identifier, in ASCII bytes.
pub const MAX_SURFACE_ID_LEN: usize = 64;

const INTERNAL_PREFIX: &str = "__loof_";
const INTERNAL_POPUP_ID: &str = "__loof_internal_popup__";
const INTERNAL_SETTINGS_ID: &str = "__loof_internal_settings__";

/// Canonical, path-safe identity used to route one loof surface.
///
/// Public identifiers are lowercase ASCII slugs. Runtime-owned identities are deliberately outside
/// that grammar and can only be constructed through their dedicated constructors.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SurfaceId(String);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SurfaceIdError {
    reason: &'static str,
}

impl SurfaceIdError {
    fn new(reason: &'static str) -> Self {
        Self { reason }
    }
}

impl fmt::Display for SurfaceIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid surface identifier: {}", self.reason)
    }
}

impl std::error::Error for SurfaceIdError {}

impl SurfaceId {
    /// Normalize and validate an identifier originating from user configuration.
    pub fn new_public(raw: &str) -> Result<Self, SurfaceIdError> {
        let normalized = raw.trim().to_ascii_lowercase();
        validate_public(&normalized)?;
        Ok(Self(normalized))
    }

    /// Return the private identity reserved for the shared popup surface.
    pub fn internal_popup() -> Self {
        Self(INTERNAL_POPUP_ID.to_owned())
    }

    pub fn is_internal_popup(&self) -> bool {
        self.0 == INTERNAL_POPUP_ID
    }

    /// Return the private identity reserved for the on-demand Settings application.
    pub fn internal_settings() -> Self {
        Self(INTERNAL_SETTINGS_ID.to_owned())
    }

    pub fn is_internal_settings(&self) -> bool {
        self.0 == INTERNAL_SETTINGS_ID
    }

    pub fn is_internal(&self) -> bool {
        self.is_internal_popup() || self.is_internal_settings()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }

    /// Create a unique public identifier while preserving the 64-byte ceiling.
    pub fn with_numeric_suffix(&self, number: usize) -> Self {
        debug_assert!(!self.is_internal());
        let suffix = format!("-{number}");
        let keep = MAX_SURFACE_ID_LEN.saturating_sub(suffix.len());
        let base = &self.0[..self.0.len().min(keep)];
        Self(format!("{base}{suffix}"))
    }

    fn from_wire(raw: String) -> Result<Self, SurfaceIdError> {
        if matches!(raw.as_str(), INTERNAL_POPUP_ID | INTERNAL_SETTINGS_ID) {
            return Ok(Self(raw));
        }
        validate_public(&raw)?;
        Ok(Self(raw))
    }
}

fn validate_public(value: &str) -> Result<(), SurfaceIdError> {
    if value.is_empty() {
        return Err(SurfaceIdError::new("the value is empty"));
    }
    if value.len() > MAX_SURFACE_ID_LEN {
        return Err(SurfaceIdError::new("the value exceeds 64 ASCII bytes"));
    }
    if !value.is_ascii() {
        return Err(SurfaceIdError::new("only lowercase ASCII is accepted"));
    }
    if value.starts_with(INTERNAL_PREFIX) {
        return Err(SurfaceIdError::new("the __loof_ namespace is private"));
    }
    let mut chars = value.bytes();
    if !chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        return Err(SurfaceIdError::new(
            "the first character must be a lowercase letter or digit",
        ));
    }
    if !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-')) {
        return Err(SurfaceIdError::new(
            "accepted characters are lowercase ASCII letters, digits, '-' and '_'",
        ));
    }
    if is_windows_device_name(value) {
        return Err(SurfaceIdError::new(
            "the value is a reserved Windows device name",
        ));
    }
    Ok(())
}

fn is_windows_device_name(value: &str) -> bool {
    matches!(value, "con" | "prn" | "aux" | "nul")
        || value
            .strip_prefix("com")
            .or_else(|| value.strip_prefix("lpt"))
            .is_some_and(|suffix| {
                matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            })
}

impl AsRef<str> for SurfaceId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Borrow<str> for SurfaceId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for SurfaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for SurfaceId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SurfaceId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::from_wire(String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_ids_are_normalized_at_the_config_boundary() {
        assert_eq!(
            SurfaceId::new_public("  Dock-LEFT_2 ").unwrap().as_str(),
            "dock-left_2"
        );
    }

    #[test]
    fn unsafe_and_reserved_ids_are_rejected() {
        for value in [
            "../dock",
            "a/b",
            "dock.left",
            "café",
            "_dock",
            "con",
            "COM1",
            "__loof_x",
        ] {
            assert!(SurfaceId::new_public(value).is_err(), "{value}");
        }
    }

    #[test]
    fn wire_format_accepts_only_canonical_public_ids_and_private_runtime_ids() {
        assert!(serde_json::from_str::<SurfaceId>(r#""dock-left""#).is_ok());
        assert!(serde_json::from_str::<SurfaceId>(r#""Dock-Left""#).is_err());
        assert_eq!(
            serde_json::from_str::<SurfaceId>(r#""__loof_internal_popup__""#).unwrap(),
            SurfaceId::internal_popup()
        );
        assert_eq!(
            serde_json::from_str::<SurfaceId>(r#""__loof_internal_settings__""#).unwrap(),
            SurfaceId::internal_settings()
        );
    }

    #[test]
    fn numeric_suffix_preserves_the_length_limit() {
        let id = SurfaceId::new_public(&"a".repeat(MAX_SURFACE_ID_LEN)).unwrap();
        let suffixed = id.with_numeric_suffix(12);
        assert_eq!(suffixed.as_str().len(), MAX_SURFACE_ID_LEN);
        assert!(suffixed.as_str().ends_with("-12"));
    }
}
