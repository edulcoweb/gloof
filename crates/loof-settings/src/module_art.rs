//! The Module pictograms, shown on the cards of the "Add a Module" catalog.
//!
//! The drawings take up those of the old Settings catalog (`moduleIllustration`, removed with
//! it): 24 × 24, `currentColor` stroke. A type without a drawing gets a generic pictogram. Like
//! the kit icons, they are SVG assets that GPUI tints by `text_color`: [`SettingsAssets`]
//! serves them alongside the kit's.
//!
//! Limit: the own illustration of an installed Module (`illustration_data_uri`) is not yet
//! shown; it gets the generic pictogram.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};
use loof_gpui_kit::icons::KitAssets;

const PREFIX: &str = "settings/modules/";
/// The pointer of the Effect illustrations (`effect_art`), solid.
pub const POINTER: &str = "settings/art/pointer.svg";
const POINTER_MARKUP: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="currentColor" d="M5 2.5 19.5 12l-6.4 1.3 3.6 6.6-2.6 1.4-3.6-6.6L5 19.5z"/></svg>"#;
const GENERIC: &str = "generic";

/// The drawings, by Module type. `fill`: solid shape; `opacity`: faded stroke.
const DRAWINGS: [(&str, &str); 28] = [
    (
        "brand",
        r#"<ellipse cx="8" cy="12" rx="3" ry="3.6"/><ellipse cx="16" cy="12" rx="3" ry="3.6"/><ellipse fill="currentColor" stroke="none" cx="8" cy="12" rx="1.4" ry="1.8"/>"#,
    ),
    (
        "applications",
        r#"<rect x="2.5" y="5" width="19" height="14" rx="4"/><rect fill="currentColor" stroke="none" x="5.5" y="8" width="5" height="5" rx="1.3"/><rect x="13.5" y="8" width="5" height="5" rx="1.3"/><path d="M8 15.5h8"/>"#,
    ),
    (
        "active_window",
        r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M2.5 8h19"/><circle fill="currentColor" stroke="none" cx="6" cy="6" r="1"/><path d="M6 13h7M6 16h11"/><rect x="16" y="10.5" width="3" height="3" rx=".4"/>"#,
    ),
    (
        "start",
        r#"<path fill="currentColor" stroke="none" d="M3 4.2 10.5 3v8H3zm8.5-1.35L21 1.5V11h-9.5zM3 12h7.5v8L3 18.8zm8.5 0H21v9.5l-9.5-1.35z"/>"#,
    ),
    (
        "system_menu",
        r#"<path d="M12 2.5v8M6.8 5.7a7.5 7.5 0 1 0 10.4 0"/><path opacity=".45" d="M5 19h14"/>"#,
    ),
    (
        "scratchpad",
        r#"<path d="M6 3h9l4 4v14H6z"/><path d="M15 3v4h4"/><path opacity=".45" d="M9 11h7M9 14.5h7M9 18h4"/>"#,
    ),
    (
        "datetime",
        r#"<rect x="3.5" y="5" width="17" height="15" rx="2.5"/><path d="M7.5 3v4M16.5 3v4M3.5 9h17"/><circle cx="15.5" cy="14.5" r="3.2"/><path d="M15.5 12.7v2l1.4.8"/>"#,
    ),
    (
        "cpu",
        r#"<rect x="6" y="6" width="12" height="12" rx="2"/><rect x="9" y="9" width="6" height="6" rx="1"/><path d="M9 2.5V6m6-3.5V6M9 18v3.5m6-3.5v3.5M2.5 9H6m-3.5 6H6M18 9h3.5M18 15h3.5"/>"#,
    ),
    (
        "ram",
        r#"<rect x="3" y="7" width="18" height="10" rx="2"/><path d="M7 10v4m3-4v4m3-4v4m3-4v4M6 17v2m4-2v2m4-2v2m4-2v2"/>"#,
    ),
    (
        "disk",
        r#"<ellipse cx="12" cy="6" rx="8" ry="3"/><path d="M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/><circle fill="currentColor" stroke="none" cx="16.5" cy="18" r="1"/>"#,
    ),
    (
        "net",
        r#"<path d="M4 9.5a11 11 0 0 1 16 0M7 13a7 7 0 0 1 10 0M10.2 16.2a2.7 2.7 0 0 1 3.6 0"/><circle fill="currentColor" stroke="none" cx="12" cy="19" r="1.4"/>"#,
    ),
    (
        "bat",
        r#"<rect x="3" y="7" width="16" height="10" rx="2"/><path d="M19 10h2v4h-2"/><path fill="currentColor" stroke="none" d="M6 10h8v4H6z"/>"#,
    ),
    (
        "vol",
        r#"<path d="M4 10h4l5-4v12l-5-4H4z"/><path d="M16 9a4.5 4.5 0 0 1 0 6m2.5-8.5a8 8 0 0 1 0 11"/>"#,
    ),
    (
        "notifications",
        r#"<path d="M5 17h14l-2-3V9a5 5 0 0 0-10 0v5zM10 20h4"/><circle fill="currentColor" stroke="none" cx="18.5" cy="5.5" r="2"/>"#,
    ),
    (
        "systray",
        r#"<rect x="2.5" y="6" width="19" height="12" rx="3"/><circle fill="currentColor" stroke="none" cx="7" cy="12" r="1.5"/><circle fill="currentColor" stroke="none" cx="12" cy="12" r="1.5"/><circle fill="currentColor" stroke="none" cx="17" cy="12" r="1.5"/>"#,
    ),
    ("label", r#"<path d="M5 6V3h14v3M12 3v18M8.5 21h7"/>"#),
    (
        "spacer",
        r#"<path d="M3 5v14m18-14v14M6 12h12m-9-3-3 3 3 3m6-6 3 3-3 3"/>"#,
    ),
    ("separator", r#"<path d="M12 3v18"/>"#),
    (
        "mic",
        r#"<rect x="9" y="2.7" width="6" height="11.4" rx="3"/><path d="M5.7 11.4a6.3 6.3 0 0 0 12.6 0M12 17.7V21M9 21h6"/>"#,
    ),
    (
        "media",
        r#"<path d="M9 18V6l10-2v12"/><circle cx="6.5" cy="18" r="2.5"/><circle cx="16.5" cy="16" r="2.5"/>"#,
    ),
    (
        "windows_update",
        r#"<path d="M19.5 12a7.5 7.5 0 1 1-2.25-5.4"/><path d="M18 2.85v4.2h-4.2"/>"#,
    ),
    (
        "privacy",
        r#"<rect x="2.7" y="6.6" width="12.9" height="10.8" rx="2.4"/><path d="M15.6 10.65l5.7-3.15v9l-5.7-3.15z"/>"#,
    ),
    (
        "language",
        r#"<rect x="2.7" y="6" width="18.6" height="12" rx="2.4"/><path d="M6.6 10h.01M10.2 10h.01M13.8 10h.01M17.4 10h.01M8.4 14h7.2"/>"#,
    ),
    (
        "gpu",
        r#"<rect x="2.5" y="6" width="19" height="11.5" rx="2.2"/><circle cx="15.5" cy="11.8" r="3"/><path d="M6.5 10h3M6.5 13.5h3"/><path opacity=".45" d="M5.5 17.5v3"/>"#,
    ),
    (
        "bluetooth",
        r#"<path d="M6.9 7.8l9.3 8.1L12 19.8V4.2l4.2 3.9-9.3 8.1"/>"#,
    ),
    (
        "brightness",
        r#"<circle cx="12" cy="12" r="4"/><path d="M12 2.5v2.5M12 19v2.5M2.5 12H5M19 12h2.5M5.3 5.3l1.8 1.8M16.9 16.9l1.8 1.8M5.3 18.7l1.8-1.8M16.9 7.1l1.8-1.8"/>"#,
    ),
    (
        "weather",
        r#"<circle cx="8.5" cy="8" r="3"/><path d="M8.5 2v1.6M2.6 8H4M3.8 3.8l1 1M13.2 3.8l-1 1"/><path d="M9.5 21.5h8.6a4.1 4.1 0 0 0 .4-8.2 5.6 5.6 0 0 0-10.7 1.2 3.5 3.5 0 0 0 1.7 7z"/>"#,
    ),
    (
        GENERIC,
        r#"<rect x="4" y="4" width="16" height="16" rx="4"/><path d="M8 12h8M12 8v8"/>"#,
    ),
];

fn drawing(name: &str) -> Option<&'static str> {
    DRAWINGS
        .iter()
        .find(|(type_name, _)| *type_name == name)
        .map(|(_, body)| *body)
}

/// The Module type has its own drawing (the generic one does not count).
pub fn has_drawing(module_type: &str) -> bool {
    module_type != GENERIC && drawing(module_type).is_some()
}

/// The asset path of a Module type's pictogram (the generic one for a type without a drawing).
pub fn path(module_type: &str) -> SharedString {
    let name = if has_drawing(module_type) {
        module_type
    } else {
        GENERIC
    };
    SharedString::from(format!("{PREFIX}{name}.svg"))
}

fn markup(path: &str) -> Option<String> {
    let name = path.strip_prefix(PREFIX)?.strip_suffix(".svg")?;
    let body = drawing(name)?;
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    ))
}

/// The Settings asset source: the Module pictograms, then the kit's.
pub struct SettingsAssets;

impl AssetSource for SettingsAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == POINTER {
            return Ok(Some(Cow::Borrowed(POINTER_MARKUP.as_bytes())));
        }
        if path.starts_with(PREFIX) {
            return Ok(markup(path).map(|text| Cow::Owned(text.into_bytes())));
        }
        KitAssets.load(path)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let mut assets = KitAssets.list(path)?;
        assets.extend(
            DRAWINGS
                .iter()
                .map(|(name, _)| SharedString::from(format!("{PREFIX}{name}.svg")))
                .filter(|asset| asset.starts_with(path)),
        );
        Ok(assets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_drawing_is_a_loadable_svg() {
        for (name, _) in DRAWINGS {
            let asset = format!("{PREFIX}{name}.svg");
            let bytes = SettingsAssets.load(&asset).unwrap().expect("asset");
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(
                text.starts_with("<svg") && text.ends_with("</svg>"),
                "{name}"
            );
            assert!(text.contains("viewBox"), "{name}");
            assert!(
                !text.contains("class="),
                "{name}: classes do not style a mask SVG"
            );
        }
    }

    #[test]
    fn a_type_without_a_drawing_gets_the_generic_one() {
        assert_eq!(path("cpu").as_ref(), "settings/modules/cpu.svg");
        assert_eq!(path("systray").as_ref(), "settings/modules/systray.svg");
        assert_eq!(path("toaster").as_ref(), "settings/modules/generic.svg");
        assert!(has_drawing("cpu") && !has_drawing("toaster") && !has_drawing("generic"));
        assert!(SettingsAssets.load(&path("toaster")).unwrap().is_some());
        assert!(
            SettingsAssets
                .load("settings/modules/absent.svg")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn the_kit_icons_are_still_served() {
        let chevron = loof_gpui_kit::icons::Icon::ChevronDown.path();
        assert!(SettingsAssets.load(&chevron).unwrap().is_some());
        assert!(SettingsAssets.load(POINTER).unwrap().is_some());
        let listed = SettingsAssets.list("settings/modules/").unwrap();
        assert_eq!(listed.len(), DRAWINGS.len());
    }
}
