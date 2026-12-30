//! Material compatibility on this machine (233): the verdict the
//! core attaches to `appearance.material_support` of each snapshot, and what Settings does with it.
//!
//! - **Custom Blur** (`blur`) and **Custom Glass** (`custom-glass`) capture the screen and
//!   process it on the GPU: always a cost warning; **blocked** when the core declares them
//!   incompatible (Windows build, Windows.Graphics.Capture capture, exclusion contract, Direct3D
//!   device). An unknown verdict warns without blocking.
//! - **Windows Blur** (`wallpaper`): blocked if incompatible; warned when Windows
//!   transparency effects are turned off.
//!
//! The block only prevents **choosing** the value: a value already saved is never
//! rewritten (no fallback); Settings then explains why the surface only shows its
//! tint.

use serde::Deserialize;

/// The cost text common to the materials that capture the screen.
pub const CAPTURE_COST: &str = "Records the screen and processes it on the GPU: it may increase GPU, power and fan usage, especially on a laptop on battery.";

/// The verdict of a material: `compatible`, `incompatible`, `preference_off` or `unknown`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Verdict {
    pub status: String,
    pub reason: Option<String>,
}

/// `appearance.material_support` of a core snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MaterialSupport {
    pub windows_build: Option<u32>,
    pub transparency_effects: Option<bool>,
    pub wallpaper: Verdict,
    pub custom_blur: Verdict,
}

/// What Settings does with a material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Availability {
    Ready,
    /// Selectable, with a warning.
    Warn(String),
    /// Not selectable on this machine, with the reason.
    Blocked(String),
}

impl Availability {
    pub fn is_blocked(&self) -> bool {
        matches!(self, Self::Blocked(_))
    }
}

/// The readable label of a material that has a verdict.
fn label(material: &str) -> &'static str {
    match material {
        "blur" => "Blur",
        "custom-glass" => "Glass",
        _ => "Windows Blur",
    }
}

/// Settings' notice about `material`; without a core verdict (offline, old core), the
/// capture materials warn without blocking.
pub fn availability(support: Option<&MaterialSupport>, material: &str) -> Availability {
    match material {
        "blur" | "custom-glass" => {
            let verdict = support.map(|support| &support.custom_blur);
            match verdict.map(|verdict| verdict.status.as_str()) {
                Some("incompatible") => Availability::Blocked(
                    verdict
                        .and_then(|verdict| verdict.reason.clone())
                        .unwrap_or_else(|| {
                            format!("{} is not supported on this PC.", label(material))
                        }),
                ),
                Some("compatible") => Availability::Warn(CAPTURE_COST.to_owned()),
                _ => Availability::Warn(format!(
                    "{CAPTURE_COST} Compatibility on this PC is unknown."
                )),
            }
        }
        "wallpaper" => match support.map(|support| &support.wallpaper) {
            Some(verdict) if verdict.status == "incompatible" => Availability::Blocked(
                verdict
                    .reason
                    .clone()
                    .unwrap_or_else(|| "Windows Blur is not supported on this PC.".to_owned()),
            ),
            Some(verdict) if verdict.status == "preference_off" => {
                Availability::Warn(verdict.reason.clone().unwrap_or_default())
            }
            _ => Availability::Ready,
        },
        _ => Availability::Ready,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn support(custom: &str, wallpaper: &str) -> MaterialSupport {
        MaterialSupport {
            windows_build: Some(26_100),
            transparency_effects: Some(true),
            wallpaper: Verdict {
                status: wallpaper.to_owned(),
                reason: Some("wallpaper reason".to_owned()),
            },
            custom_blur: Verdict {
                status: custom.to_owned(),
                reason: Some("requires build 28000".to_owned()),
            },
        }
    }

    #[test]
    fn capture_materials_are_blocked_when_incompatible_and_always_cost_a_warning() {
        let incompatible = support("incompatible", "compatible");
        for material in ["blur", "custom-glass"] {
            assert_eq!(
                availability(Some(&incompatible), material),
                Availability::Blocked("requires build 28000".to_owned())
            );
            assert_eq!(
                availability(Some(&support("compatible", "compatible")), material),
                Availability::Warn(CAPTURE_COST.to_owned())
            );
            assert!(matches!(
                availability(None, material),
                Availability::Warn(text) if text.ends_with("unknown.")
            ));
        }
        assert_eq!(
            availability(Some(&incompatible), "mica"),
            Availability::Ready
        );
    }

    #[test]
    fn windows_blur_warns_when_transparency_is_off() {
        assert_eq!(
            availability(Some(&support("compatible", "preference_off")), "wallpaper"),
            Availability::Warn("wallpaper reason".to_owned())
        );
        assert!(
            availability(Some(&support("compatible", "incompatible")), "wallpaper").is_blocked()
        );
        assert_eq!(availability(None, "wallpaper"), Availability::Ready);
    }

    #[test]
    fn the_core_snapshot_shape_deserializes() {
        let value = serde_json::json!({
            "windows_build": 26100,
            "transparency_effects": true,
            "wallpaper": { "status": "compatible" },
            "custom_blur": { "status": "incompatible", "reason": "r" }
        });
        let parsed: MaterialSupport = serde_json::from_value(value).expect("valid");
        assert_eq!(parsed.custom_blur.status, "incompatible");
        assert_eq!(parsed.windows_build, Some(26_100));
    }
}
