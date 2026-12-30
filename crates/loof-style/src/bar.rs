//! Bar slice: derived from the registry (`consumers` contains `"bar"`)
//! instead of a hand-written `TOKENS` list. The CSS names remain those of the text evaluated by the
//! layers (unchanged); only the output (`Style`) is now indexed by id.

use crate::resolve::Token;

/// All the tokens of the Bar slice.
pub fn tokens() -> &'static [Token] {
    crate::derive::bar_tokens()
}

/// Resolution of the registry defaults alone for the Bar slice — before the first `ToUi::Style`.
pub fn defaults() -> crate::resolve::Style {
    crate::derive::defaults(tokens())
}

/// The eight tokens of the treatment and adaptive contrast of the Bar's Applications (ids
/// `bar.modules.applications.icons.*`), in the order read by
/// `loof-gpui-host::icon_filter`. They follow `bar.app-icons.*` until the module has its own.
pub fn application_icon() -> [Token; 8] {
    crate::derive::icon_treatment(
        "bar.modules.applications.icons",
        "bar.modules.applications.adaptive-icon-contrast.enabled",
    )
}

/// The same eight tokens for the Bar's Tray: they follow `bar.app-icons.*` until the Tray
/// has its own.
pub fn tray_icon() -> [Token; 8] {
    crate::derive::icon_treatment(
        "bar.modules.tray.icons",
        "bar.modules.tray.adaptive-icon-contrast.enabled",
    )
}

/// The same eight tokens for Active window, a module of the Bar alone: its root
/// is read, and follows `bar.app-icons.*` until it has its own.
pub fn active_window_icon() -> [Token; 8] {
    crate::derive::icon_treatment(
        "modules.active-window.icons",
        "modules.active-window.adaptive-icon-contrast.enabled",
    )
}

/// Grain of the band's glass.
pub fn glass() -> crate::glass::Glass {
    crate::glass::glass("bar")
}

/// Veil of the the band's system material (Acrylic, Thin).
pub fn veil() -> crate::glass::Veil {
    crate::glass::veil("bar")
}

/// Root-scope selectors of the Bar in the current files.
pub const ROOTS: &[&str] = &[":root", "html", ".bar"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_include_the_application_icon_and_separator_ids() {
        let ids: Vec<&str> = tokens().iter().map(|t| t.id).collect();
        for token in application_icon()
            .into_iter()
            .chain(tray_icon())
            .chain(active_window_icon())
        {
            assert!(
                ids.contains(&token.id),
                "{} missing from bar::tokens()",
                token.id
            );
        }
        for suffix in ["width", "height", "radius"] {
            let id = format!("bar.modules.separator.{suffix}");
            assert!(
                ids.contains(&id.as_str()),
                "{id} missing from bar::tokens()"
            );
        }
    }
}
