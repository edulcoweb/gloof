//! The `brightness` topic: the screens of this computer that can be dimmed from here, and the
//! brightness of each.
//!
//! Every field has a default, so a host and a core of different versions still understand each
//! other. The topic lists every screen the computer has, in the order of the monitor list (the
//! primary one first), because the Bar that shows it has to find its own: [`BrightnessDisplay::device`]
//! (the GDI name, `\\.\DISPLAY2`), [`BrightnessDisplay::physical_id`] (the EDID identity) and
//! [`BrightnessDisplay::primary`] are what a surface's `monitor` target is resolved against.
//!
//! A screen is either adjustable or not: the built-in panel answers WMI, an external screen
//! answers DDC/CI (or not, then it is not adjustable and the Flyout only counts it). An adjustable
//! screen whose level has not been read yet has no [`BrightnessDisplay::percent`].
//!
//! Its commands are [`SET`] with `{ "device": "\\.\DISPLAY2", "pct": 0..=100 }`, [`STEP`] with
//! `{ "device": ..., "delta": -100..=100 }` (the wheel: relative to the level the core already
//! holds, so that quick notches add up) and [`NIGHT_LIGHT`], which opens the Windows night light
//! settings (there is no public API to switch it).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Topic the core publishes [`BrightnessStatus`] on.
pub const TOPIC: &str = "brightness";

/// The command that sets the brightness of a screen.
pub const SET: &str = "module.brightness.set";
/// The command that moves the brightness of a screen by a number of percent.
pub const STEP: &str = "module.brightness.step";
/// The command that opens the Windows night light settings.
pub const NIGHT_LIGHT: &str = "module.brightness.night_light";

/// One screen of this computer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrightnessDisplay {
    /// The GDI name of the screen (`\\.\DISPLAY2`), which also identifies it in the commands.
    pub device: String,
    /// The EDID identity of the screen (`edid:...`), when it exposes one.
    pub physical_id: Option<String>,
    pub primary: bool,
    /// What the Flyout calls it: the name in its EDID, `Built-in display` for a laptop's panel.
    pub name: String,
    /// The built-in panel of a laptop (WMI), as opposed to an external screen (DDC/CI).
    pub internal: bool,
    /// Whether Windows lets this screen be dimmed from here. `false`: no WMI level, no DDC/CI.
    pub adjustable: bool,
    /// The brightness in percent; `None` while an adjustable screen has not answered yet.
    pub percent: Option<u8>,
}

/// Payload of [`TOPIC`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrightnessStatus {
    pub displays: Vec<BrightnessDisplay>,
}

impl BrightnessStatus {
    /// Reads a payload; `None` for anything that is not an object.
    pub fn from_payload(payload: &Value) -> Option<Self> {
        serde_json::from_value(payload.clone()).ok()
    }

    /// The screens that can be dimmed, in the order of the list.
    pub fn adjustable(&self) -> impl Iterator<Item = &BrightnessDisplay> {
        self.displays.iter().filter(|display| display.adjustable)
    }

    /// How many screens cannot be dimmed from here.
    pub fn unadjustable(&self) -> usize {
        self.displays
            .iter()
            .filter(|display| !display.adjustable)
            .count()
    }

    pub fn find(&self, device: &str) -> Option<&BrightnessDisplay> {
        self.displays
            .iter()
            .find(|display| display.device.eq_ignore_ascii_case(device))
    }

    /// The screen a surface whose `monitor` target is `target` is on: `primary` (or nothing), a GDI
    /// device (`\\.\DISPLAY2`) or an EDID identity (`edid:...`). A target that is not connected
    /// reads as the primary screen, as the surface itself falls back to it.
    pub fn screen_of(&self, target: &str) -> Option<&BrightnessDisplay> {
        let target = target.trim();
        let primary = || self.displays.iter().find(|display| display.primary);
        if target.is_empty() || target.eq_ignore_ascii_case("primary") {
            return primary();
        }
        self.displays
            .iter()
            .find(|display| {
                display.device.eq_ignore_ascii_case(target)
                    || display
                        .physical_id
                        .as_deref()
                        .is_some_and(|id| id.eq_ignore_ascii_case(target))
            })
            .or_else(primary)
    }
}

/// The brightness a step of `delta` percent leads to from `current`, kept within 0..=100.
pub fn stepped(current: u8, delta: i32) -> u8 {
    (i32::from(current) + delta).clamp(0, 100) as u8
}

/// The `{ "device", "pct" }` of `module.brightness.set`; `None` for anything else (a missing or
/// empty device, a percentage that is not a number between 0 and 100).
pub fn set_params(params: &Value) -> Option<(String, u8)> {
    let device = device_param(params)?;
    let pct = params.get("pct")?.as_f64()?;
    (0. ..=100.)
        .contains(&pct)
        .then(|| (device, pct.round() as u8))
}

/// The `{ "device", "delta" }` of `module.brightness.step`; `None` for anything else (a delta that
/// is not a whole number between -100 and 100).
pub fn step_params(params: &Value) -> Option<(String, i32)> {
    let device = device_param(params)?;
    let delta = params.get("delta")?.as_i64()?;
    (-100..=100)
        .contains(&delta)
        .then_some((device, delta as i32))
}

/// A device name is short and printable: it comes from a connection that is local, but a command
/// names what it acts on, and what it names must be one of the screens.
fn device_param(params: &Value) -> Option<String> {
    let device = params.get("device")?.as_str()?.trim();
    (!device.is_empty() && device.len() <= 64 && !device.chars().any(char::is_control))
        .then(|| device.to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn display(device: &str, adjustable: bool, percent: Option<u8>) -> BrightnessDisplay {
        BrightnessDisplay {
            device: device.into(),
            adjustable,
            percent,
            ..BrightnessDisplay::default()
        }
    }

    #[test]
    fn a_payload_reads_with_defaults_from_an_older_or_newer_peer() {
        let status = BrightnessStatus::from_payload(&json!({
            "displays": [{ "device": "\\\\.\\DISPLAY1", "adjustable": true, "future": 1 }],
            "later": true
        }))
        .unwrap();
        assert_eq!(status.displays.len(), 1);
        assert!(status.displays[0].adjustable);
        assert_eq!(status.displays[0].percent, None);
        assert!(!status.displays[0].internal);
        assert_eq!(BrightnessStatus::from_payload(&json!(3)), None);
        assert_eq!(
            BrightnessStatus::from_payload(&json!({})),
            Some(BrightnessStatus::default())
        );
    }

    #[test]
    fn the_screens_that_cannot_be_dimmed_are_counted_not_listed() {
        let status = BrightnessStatus {
            displays: vec![
                display("a", true, Some(70)),
                display("b", false, None),
                display("c", true, None),
                display("d", false, None),
            ],
        };
        let adjustable: Vec<&str> = status
            .adjustable()
            .map(|display| display.device.as_str())
            .collect();
        assert_eq!(adjustable, ["a", "c"]);
        assert_eq!(status.unadjustable(), 2);
        assert_eq!(
            status.find("B").map(|display| display.adjustable),
            Some(false)
        );
        assert!(status.find("z").is_none());
    }

    #[test]
    fn a_step_stays_between_zero_and_one_hundred() {
        assert_eq!(stepped(70, 5), 75);
        assert_eq!(stepped(98, 5), 100);
        assert_eq!(stepped(3, -5), 0);
        assert_eq!(stepped(0, -1), 0);
        assert_eq!(stepped(100, 100), 100);
    }

    #[test]
    fn the_set_command_takes_a_screen_and_a_percentage() {
        let device = "\\\\.\\DISPLAY2";
        assert_eq!(
            set_params(&json!({ "device": device, "pct": 40 })),
            Some((device.to_owned(), 40))
        );
        assert_eq!(
            set_params(&json!({ "device": device, "pct": 40.6 })),
            Some((device.to_owned(), 41))
        );
        for bad in [
            json!({}),
            json!({ "pct": 40 }),
            json!({ "device": "", "pct": 40 }),
            json!({ "device": device }),
            json!({ "device": device, "pct": -1 }),
            json!({ "device": device, "pct": 101 }),
            json!({ "device": device, "pct": "40" }),
            json!({ "device": 3, "pct": 40 }),
            json!({ "device": "a\nb", "pct": 40 }),
            json!({ "device": "x".repeat(65), "pct": 40 }),
            json!(null),
        ] {
            assert_eq!(set_params(&bad), None, "{bad}");
        }
    }

    #[test]
    fn the_step_command_takes_a_screen_and_a_whole_delta() {
        let device = "\\\\.\\DISPLAY2";
        assert_eq!(
            step_params(&json!({ "device": device, "delta": -5 })),
            Some((device.to_owned(), -5))
        );
        for bad in [
            json!({ "device": device }),
            json!({ "device": device, "delta": 101 }),
            json!({ "device": device, "delta": -101 }),
            json!({ "device": device, "delta": 2.5 }),
            json!({ "device": device, "delta": "5" }),
            json!({ "delta": 5 }),
        ] {
            assert_eq!(step_params(&bad), None, "{bad}");
        }
    }

    #[test]
    fn the_commands_are_in_the_namespace_of_the_module() {
        use crate::module_detail::DetailModule;
        for (method, name) in [(SET, "set"), (STEP, "step"), (NIGHT_LIGHT, "night_light")] {
            assert_eq!(
                crate::bar_modules::parse_module_command(method),
                Some((DetailModule::Brightness, name))
            );
        }
    }

    #[test]
    fn a_surface_finds_its_screen_by_its_monitor_target() {
        let screen = |device: &str, primary: bool| BrightnessDisplay {
            device: device.into(),
            physical_id: Some(format!("edid:{device}")),
            primary,
            ..BrightnessDisplay::default()
        };
        let status = BrightnessStatus {
            displays: vec![
                screen("one", true),
                screen("two", false),
                screen("three", false),
            ],
        };
        let device = |target: &str| status.screen_of(target).map(|d| d.device.as_str());
        assert_eq!(device("primary"), Some("one"));
        assert_eq!(device(" PRIMARY "), Some("one"));
        assert_eq!(device(""), Some("one"));
        assert_eq!(device("THREE"), Some("three"));
        assert_eq!(device("edid:two"), Some("two"));
        // A screen that is not connected is the primary one, as for the surface.
        assert_eq!(device("four"), Some("one"));
        assert!(BrightnessStatus::default().screen_of("primary").is_none());
    }
}
